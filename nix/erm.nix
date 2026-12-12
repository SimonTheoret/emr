{
  pkgs,
  crane,
  features ? [ "json" ],
  static ? false,
  noDefaultFeature ? false,
}:
let
  toolchain = p: p.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
  craneLibDynamic = (crane.mkLib pkgs).overrideToolchain toolchain;
  craneLibStatic = (crane.mkLib pkgs.pkgsStatic).overrideToolchain toolchain;
  craneLib = if static then craneLibStatic else craneLibDynamic;

  metadata = craneLib.crateNameFromCargoToml { cargoToml = ../Cargo.toml; };
  name = metadata.pname;
  version = metadata.version;

  commonArgs = {
    meta = {
      license = pkgs.lib.licenses.mit;
      mainProgram = name;
      maintainers = [ "simon.theoret99@gmail.com" ];
    };

    src = craneLib.cleanCargoSource ../.;
    strictDeps = true;
    cargoBuildExtraArgs =
      pkgs.lib.optionalString (features != [ ]) ("--features " + (pkgs.lib.strings.join "," features))
      + pkgs.lib.optionalString noDefaultFeature " --no-default-features";
  };
  staticArgs = {
    CARGO_BUILD_RUSTFLAGS = "-C target-feature=+crt-static";
  };

  # Only the artifact selected below is evaluated and built.
  cargoArtifacts = craneLib.buildDepsOnly commonArgs // pkgs.lib.optionalAttrs static staticArgs;
in
{
  erm = craneLib.buildPackage (
    {
      inherit cargoArtifacts;
      doCheck = true;
      postInstall = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
        ${pkgs.binutils}/bin/strip --strip-unneeded "$out/bin/${name}"
      '';
      installCheckPhase = ''
        runHook preInstallCheck
        test "$("$out/bin/${name}" --version)" = "${name} ${version}"
        runHook postInstallCheck
      '';
    }
    // commonArgs
  );
}
