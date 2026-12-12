{
  pkgs,
  name,
  version,
  features ? [ "json" ],
  static ? false,
  noDefaultFeature ? false,
}:
let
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

  rust =
    if static then
      pkgs.pkgsStatic.buildPackages.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml
    else
      pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
  rustPlatform = pkgs.makeRustPlatform {
    cargo = rust;
    rustc = rust;
  };
in
rustPlatform.buildRustPackage {
  pname = name;
  inherit version;
  src = ../.;
  cargoLock.lockFile = ../Cargo.lock;
  doInstallCheck = true;
  inherit installCheckPhase;
  buildFeatures = features;
  buildNoDefaultFeatures = noDefaultFeature;
  postInstall = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
    ${pkgs.binutils}/bin/strip --strip-unneeded "$out/bin/${name}"
  '';
  RUSTFLAGS = pkgs.lib.lists.optionals static [
    "--remap-path-prefix=${rust}/lib/rustlib/src/rust=/rustc"
  ];
  disallowedReferences = pkgs.lib.lists.optionals static [ rust ];
  inherit meta;
}
