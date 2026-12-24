//! How far apart a client receives replayed body frames, compared with each frame's recorded gap
//! (`tslf`). Criterion reports the mean deviation per frame, not the request's run time.

use std::{
    net::TcpListener,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use criterion::{BenchmarkId, Criterion, SamplingMode, criterion_group, criterion_main};
use http::{HeaderMap, StatusCode};
use ir::{
    ERM_HEADER_NAME, ERMRequestParts, ERMResponseParts, Exchange, FinalRequest, FinalResponse,
    Format, Id, MethodIR, MockFileName, TextOrBytes, TimedFrame, UriIR, VersionIR, serialize,
};
use reqwest::Client;
use tokio::runtime::Runtime;

const FRAME_LEN: usize = 64;
const FRAMES: usize = 20;
const GAPS: [Duration; 2] = [Duration::from_millis(1), Duration::from_millis(10)];
const STARTUP_TIMEOUT: Duration = Duration::from_secs(10);
const STARTUP_POLL: Duration = Duration::from_millis(20);

/// A recorded body of `frames` frames of `FRAME_LEN` bytes, each `gap` after the previous one.
struct FrameSchedule {
    frames: usize,
    gap: Duration,
}

impl FrameSchedule {
    fn give_label(&self) -> String {
        format!("{}ms", self.gap.as_millis())
    }

    fn give_id(&self) -> Id {
        Id::parse(format!("frame-gap-{}", self.give_label()).as_bytes()).expect("valid mock id")
    }

    fn give_exchange(&self) -> Exchange {
        let request = FinalRequest {
            parts: ERMRequestParts {
                method: MethodIR::Get,
                version: VersionIR::Http11,
                headers: HeaderMap::new().into(),
                uri: UriIR::parse("/").expect("valid uri"),
            },
            body: TextOrBytes::Text(String::new()),
            delay: Duration::ZERO,
        };
        let body = (0..self.frames)
            .map(|index| TimedFrame {
                content: TextOrBytes::Text("x".repeat(FRAME_LEN)),
                tslf: if index == 0 { Duration::ZERO } else { self.gap },
            })
            .collect();
        let response = FinalResponse {
            parts: ERMResponseParts {
                url: "http://upstream.invalid/".parse().expect("valid url"),
                version: VersionIR::Http11,
                headers: HeaderMap::new().into(),
                status: StatusCode::OK.into(),
            },
            body,
        };
        Exchange::new(request, response, self.give_id())
    }
}

/// An `erm replay` process serving a mock dir on a free port. Killed on drop.
struct ReplayServer {
    process: Child,
    url: String,
}

impl ReplayServer {
    fn start(mock_dir: &Path, format: Format, runtime: &Runtime, client: &Client) -> Self {
        // erm listens on every interface, so the port must be free on all of them.
        let port = TcpListener::bind("0.0.0.0:0")
            .and_then(|listener| listener.local_addr())
            .expect("a free port")
            .port();
        let process = Command::new(env!("CARGO_BIN_EXE_erm"))
            .arg("replay")
            .arg("--mock-dir")
            .arg(mock_dir)
            .arg("--port")
            .arg(port.to_string())
            .arg("--format")
            .arg(format.to_string())
            .stdout(Stdio::null())
            .spawn()
            .expect("erm starts");
        let mut server = Self {
            process,
            url: format!("http://127.0.0.1:{port}"),
        };
        runtime.block_on(server.wait_until_healthy(client));
        server
    }

    async fn wait_until_healthy(&mut self, client: &Client) {
        let deadline = Instant::now() + STARTUP_TIMEOUT;
        let health = format!("{}/__health", self.url);
        while Instant::now() < deadline {
            if let Some(status) = self.process.try_wait().expect("erm status") {
                panic!("erm replay exited during startup: {status}");
            }
            if client
                .get(&health)
                .send()
                .await
                .is_ok_and(|response| response.status().is_success())
            {
                return;
            }
            tokio::time::sleep(STARTUP_POLL).await;
        }
        panic!("erm replay was not healthy after {STARTUP_TIMEOUT:?}");
    }
}

impl Drop for ReplayServer {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Replays `schedule` once and returns the mean `|gap − recorded gap|` between its frames.
/// Frame `i` arrives with the chunk that completes its bytes, so coalesced frames count as gap 0.
async fn measure_gap_deviation(client: &Client, url: &str, schedule: &FrameSchedule) -> Duration {
    let mut response = client
        .get(url)
        .header(ERM_HEADER_NAME, schedule.give_id().as_str())
        .send()
        .await
        .and_then(|response| response.error_for_status())
        .expect("replayed response");
    let mut arrivals = Vec::with_capacity(schedule.frames);
    let mut received = 0;
    while let Some(chunk) = response.chunk().await.expect("replayed body") {
        let now = Instant::now();
        received += chunk.len();
        arrivals.resize(received / FRAME_LEN, now);
    }
    assert_eq!(
        received,
        schedule.frames * FRAME_LEN,
        "replayed body length"
    );
    let deviation: Duration = arrivals
        .windows(2)
        .map(|pair| (pair[1] - pair[0]).abs_diff(schedule.gap))
        .sum();
    deviation / u32::try_from(schedule.frames - 1).expect("few frames")
}

fn bench_frame_gap(criterion: &mut Criterion) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let client = Client::builder()
        .http1_only()
        .no_proxy()
        .build()
        .expect("http client");
    let mock_dir = tempfile::tempdir().expect("mock dir");
    let schedules = GAPS.map(|gap| FrameSchedule {
        frames: FRAMES,
        gap,
    });
    let format = Format::default();
    for schedule in &schedules {
        let path = mock_dir
            .path()
            .join(MockFileName::new(&schedule.give_id(), format));
        let mock = serialize(schedule.give_exchange(), format).expect("mock serialized");
        std::fs::write(path, mock).expect("mock written");
    }
    let server = ReplayServer::start(mock_dir.path(), format, &runtime, &client);

    let mut group = criterion.benchmark_group("replay_timing");
    group
        .sampling_mode(SamplingMode::Flat)
        .sample_size(20)
        .warm_up_time(Duration::from_secs(2))
        .measurement_time(Duration::from_secs(8))
        .noise_threshold(0.10)
        .significance_level(0.01);
    for schedule in &schedules {
        let id = BenchmarkId::new("frame_gap", schedule.give_label());
        group.bench_with_input(id, schedule, |bencher, schedule| {
            bencher.iter_custom(|requests| {
                runtime.block_on(async {
                    let mut total = Duration::ZERO;
                    for _ in 0..requests {
                        total += measure_gap_deviation(&client, &server.url, schedule).await;
                    }
                    total
                })
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_frame_gap);
criterion_main!(benches);
