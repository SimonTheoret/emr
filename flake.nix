{
  description = "A rust development shell";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.05";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs =
    {
      nixpkgs,
      rust-overlay,
      flake-utils,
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
          staticRust = pkgs.pkgsStatic.buildPackages.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rust;
            rustc = rust;
          };
          staticRustPlatform = pkgs.pkgsStatic.makeRustPlatform {
            cargo = staticRust;
            rustc = staticRust;
          };
          meta = {
            description = "Record and replay proxy";
            license = pkgs.lib.licenses.mit;
            mainProgram = name;
            maintainers = [ "simon.theoret99@gmail.com" ];
          };
          installCheckPhase = ''
            runHook preInstallCheck
            test "$("$out/bin/${name}" --version)" = "${name} ${version}"
            runHook postInstallCheck
          '';
          ermPackage = rustPlatform.buildRustPackage {
            pname = name;
            inherit version;
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
            doInstallCheck = true;
            inherit installCheckPhase;
            postInstall = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              ${pkgs.binutils}/bin/strip --strip-unneeded "$out/bin/${name}"
            '';
            inherit meta;
          };
          ermPackageStatic = staticRustPlatform.buildRustPackage {
            pname = name;
            inherit version;
            src = ./.;
            cargoLock.lockFile = ./Cargo.lock;
            doInstallCheck = true;
            inherit installCheckPhase;
            postInstall = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
              ${pkgs.binutils}/bin/strip --strip-unneeded "$out/bin/${name}"
            '';
            RUSTFLAGS = [ "--remap-path-prefix=${staticRust}/lib/rustlib/src/rust=/rustc" ];
            disallowedReferences = [ staticRust ];
            inherit meta;
          };
          integrationTest = import ./tests/integration {
            inherit pkgs;
            erm = ermPackage;
          };
          integrationTestStatic = import ./tests/integration {
            inherit pkgs;
            erm = ermPackageStatic;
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
          packages.default = ermPackage;
          packages.static = ermPackageStatic;

          packages.dockerImage = pkgs.pkgsStatic.dockerTools.buildLayeredImage {
            name = "${name}";
            tag = "${version}";
            contents = [
              pkgs.dockerTools.caCertificates
              ermPackageStatic
            ];

            config = {
              Entrypoint = [
                "${pkgs.lib.getExe ermPackageStatic}"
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
            ]);

            RUSTC_WRAPPER = "sccache";
          };

          formatter = pkgs.nixfmt;

          checks = pkgs.lib.optionalAttrs pkgs.stdenv.hostPlatform.isLinux {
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
                    erm = ermPackage;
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
                    erm = ermPackageStatic;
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
