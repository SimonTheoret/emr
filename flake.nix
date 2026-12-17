{
  description = "A full flake for developping ERM.";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    flake-utils.url = "github:numtide/flake-utils";
    crane.url = "github:ipetkov/crane/v0.24.0";
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      flake-utils,
      crane,
      ...
    }:
    flake-utils.lib.eachSystem
      [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ]
      (
        system:
        let
          manifest = builtins.fromTOML (builtins.readFile ./Cargo.toml);
          inherit (manifest.package) name version;
          overlays = [ (import rust-overlay) ];
          pkgs = import nixpkgs { inherit system overlays; };
          rust = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          erm =
            ((import ./nix/erm.nix) {
              inherit pkgs crane;
              static = false;
            }).erm;
          ermStatic =
            ((import ./nix/erm.nix) {
              inherit pkgs crane;
              static = true;
            }).erm;
          ermSlimStatic =
            ((import ./nix/erm.nix) {
              inherit pkgs crane;
              static = true;
              features = [ ];
            }).erm;
          ermSlim =
            ((import ./nix/erm.nix) {
              inherit pkgs crane;
              static = false;
              features = [ ];
            }).erm;

          integrationTest = import ./tests/integration {
            inherit pkgs;
            erm = erm;
          };
          integrationTestStatic = import ./tests/integration {
            inherit pkgs;
            erm = ermStatic;
          };
          healthcheckBusyBox =
            (pkgs.pkgsStatic.busybox.override {
              enableMinimal = true;
              enableAppletSymlinks = false;
              extraConfig = ''
                CONFIG_BUSYBOX y
                CONFIG_SH_IS_ASH n
                CONFIG_SH_IS_NONE y
                CONFIG_WGET y
              '';
            }).overrideAttrs
              {
                postInstall = "";
                separateDebugInfo = false;
                stripAllList = [ "bin" ];
              };
        in
        {
          packages.default = erm;
          packages.static = ermStatic;
          packages.slim = ermSlim;
          packages.slimStatic = ermSlimStatic;

          packages.dockerImage = pkgs.pkgsStatic.dockerTools.buildLayeredImage {
            name = "${name}";
            tag = "${version}";
            contents = [
              pkgs.dockerTools.caCertificates
              ermStatic
            ];

            config = {
              Entrypoint = [
                "${pkgs.lib.getExe ermStatic}"
              ];
              # A single-applet BusyBox executable runs wget directly.
              Healthcheck.Test = [
                "CMD"
                (pkgs.lib.getExe healthcheckBusyBox)
                "-q"
                "-Y"
                "off"
                "-O"
                "/dev/null"
                "http://127.0.0.1:4321/__health"
              ];
              # Docker stores health check durations in nanoseconds.
              Healthcheck.StartPeriod = 30 * 1000000000;
              Healthcheck.StartInterval = 1000000000;
              Healthcheck.Interval = 5 * 1000000000;
            };
          };

          devShells.default = pkgs.mkShell {
            buildInputs = [
              rust
            ]
            ++ (with pkgs; [
              pkg-config
              cargo-expand
              cargo-nextest
              cargo-insta
              dive
              fd
              gdb
              just
              shfmt
              actionlint
              cargo-outdated
              sccache
              python315
              ruff
              ty
            ]);

            RUSTC_WRAPPER = "sccache";
          };

          formatter = pkgs.nixfmt;

          checks = {
            python-lint =
              let
                echoPython = pkgs.python3.withPackages (ps: [ ps.requests ]);
                echoTarget = "py" + pkgs.lib.replaceStrings [ "." ] [ "" ] pkgs.python3.pythonVersion;
                sources = pkgs.lib.fileset.toSource {
                  root = ./.;
                  fileset = pkgs.lib.fileset.unions [
                    ./ruff.toml
                    ./ty.toml
                    (pkgs.lib.fileset.fileFilter (file: file.hasExt "py") ./.)
                  ];
                };
              in
              pkgs.runCommand "erm-python-lint"
                {
                  nativeBuildInputs = [
                    pkgs.ruff
                    pkgs.ty
                  ];
                }
                ''
                  cd ${sources}
                  # Run every tool, so one build reports every problem.
                  status=0
                  ruff check --no-cache . || status=1
                  ruff format --no-cache --check . || status=1
                  ty check --error-on-warning || status=1
                  ty check --error-on-warning --python ${echoPython} \
                    --python-version ${pkgs.python3.pythonVersion} tests/integration/echo.py || status=1
                  grep -qF '"tests/integration/echo.py" = "${echoTarget}"' ruff.toml || {
                    echo "ruff.toml must target ${echoTarget} for echo.py, like the NixOS VM's Python"
                    status=1
                  }
                  [ "$status" = 0 ]
                  touch "$out"
                '';
          }
          // pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            process-integration =
              pkgs.runCommand "erm-process-integration"
                {
                  nativeBuildInputs = [ pkgs.python315 ];
                  ERM_BINARY = pkgs.lib.getExe erm;
                  SSL_CERT_FILE = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
                }
                ''
                  python3 -B -m unittest discover -v -s ${./tests/integration}
                  touch "$out"
                '';
            integration = integrationTest;
            integration-static = integrationTestStatic;
          };

          apps = pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
            integration-explore = {
              type = "app";
              program =
                let
                  test = import ./tests/integration {
                    inherit pkgs;
                    erm = erm;
                    explore = true;
                  };
                in
                "${test.driverInteractive}/bin/nixos-test-driver";
            };
            integration-static-explore = {
              type = "app";
              program =
                let
                  test = import ./tests/integration {
                    inherit pkgs;
                    erm = ermStatic;
                    explore = true;
                  };
                in
                "${test.driverInteractive}/bin/nixos-test-driver";
            };
            integration = {
              type = "app";
              program = "${integrationTest.driverInteractive}/bin/nixos-test-driver";
            };
          };
        }
      );
}
