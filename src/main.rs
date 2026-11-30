use clap::Parser;
use std::{fmt::Display, path::PathBuf, sync::Arc, time::Instant};
use tracing::{debug, info, instrument};
use uuid::Uuid;

use axum::{Router, extract::Request, extract::State, routing::any};
use eyre::{Context, Result, eyre};
use futures::StreamExt;
use http_body_util::BodyDataStream as HttpBodyDataStream;
use reqwest::{Body, Response};

use tokio::{
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::spawn,
};

mod cli;
mod ir;
mod proxy;
mod record;
mod replay;
mod storage;
use crate::{
    cli::{
        AppMode::{Recording, Replaying},
        Args, FormatArg,
    },
    ir::{
        BodyStream, ERMRequest, ERMRequestParts, ERMResponse, ERMResponseParts, FinalRequest,
        FinalResponse, HeadersIR, Mock, StatusCodeIR, TimedFrame, UrlIR, VersionIR,
    },
    proxy::{sanitize_headers, upstream_url},
    record::record,
    storage::FSMatcher,
};

const SERIALIZATION_EXTENSION: &str = "ron";

#[derive(Debug, Default, Clone, Copy)]
pub enum Format {
    #[default]
    Ron,
}

impl Display for Format {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Format::Ron => "ron".fmt(f),
        }
    }
}

impl From<FormatArg> for Format {
    fn from(value: FormatArg) -> Self {
        match value {
            FormatArg::Ron => Format::Ron,
        }
    }
}

#[derive(Clone)]
struct Config {
    destination: UrlIR,
    mock_dir: PathBuf,
    format: Format,
}

// async fn forward_request(
//     req: ERMRequest,
//     state: RecordingState,
//     id: Uuid,
// ) -> Result<Response<Body>> {
//     let (client, config) = (state.client, state.config);
//     let destination = upstream_url(&config.destination, &req.uri);
//     let mut headers: http::HeaderMap = req.headers.into();
//     sanitize_headers(&mut headers);
//     let res = client
//         .request(req.method.into(), destination.0)
//         .headers(headers)
//         .version(req.version.into())
//         .body(reqwest::Body::wrap_stream(req.body.0))
//         .send()
//         .await
//         .wrap_err("Could not send the request")?;
//     let url = res.url().clone();
//     let status = res.status();
//     let res_http: http::Response<reqwest::Body> = res.into();
//     let (parts, body) = res_http.into_parts();
//     let mut last_frame_time: Option<Instant> = None;
//     let raw_res = ERMResponse {
//         url: UrlIR(url),
//         version: VersionIR::from(parts.version),
//         headers: HeadersIR::from(parts.headers),
//         status: StatusCodeIR::from(status),
//         id,
//         body: BodyStream(
//             axum::body::Body::new(axum::body::Body::from_stream(
//                 HttpBodyDataStream::new(body).map(move |b| match b {
//                     Err(e) => Err(e),
//                     Ok(bytes) => {
//                         let now = Instant::now();
//                         channel
//                             .send(TimedFrame {
//                                 content: bytes.clone(),
//                                 tslf: now - last_frame_time.unwrap_or(now),
//                             })
//                             .expect("Error when sending bytes over a channel (Sending request)");
//                         last_frame_time = Some(now);
//                         Ok(bytes)
//                     }
//                 }),
//             ))
//             .into_data_stream(),
//         ),
//     };
//     Ok(raw_res)
// }

async fn serialize_response(
    parts: ERMResponseParts,
    mut channel: UnboundedReceiver<TimedFrame>,
    mut dir: PathBuf,
) -> Result<()> {
    let id = parts.id;
    let mut data = Vec::with_capacity(1 << 5);
    while let Some(tf) = channel.recv().await {
        data.push(tf);
    }
    let ser_res = Mock::Response(FinalResponse { parts, body: data });
    let content = ser_res.to_pretty_ron()?;
    dir.push(format!("response_{}.ron", id.clone()));
    std::fs::write(dir, content)?;
    Ok(())
}

async fn serialize_request(
    parts: ERMRequestParts,
    mut channel: UnboundedReceiver<TimedFrame>,
    mut dir: PathBuf,
) -> Result<()> {
    let id = parts.id;
    let mut data = Vec::with_capacity(1 << 5);
    while let Some(tf) = channel.recv().await {
        data.push(tf);
    }
    let ser_res = Mock::Request(FinalRequest { parts, body: data });
    let content = ser_res.to_pretty_ron()?;
    dir.push(format!("request_{}.ron", id.clone()));
    std::fs::write(dir, content)?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().init();
    let args = Args::parse();
    info!("Tracing subscriber initialized");
    let config = Config {
        destination: args.destination.clone(),
        mock_dir: args.mock_dir.clone(),
        format: args.format.into(),
    };
    match args.mode {
        Replaying => replay(args, config).await,
        Recording => record(args, config).await,
    }
}
