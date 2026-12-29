{
  lib,
  rustPlatform,
}:

rustPlatform.buildRustPackage {
  pname = "tile-mover";
  version = "0.1.0";

  src = lib.cleanSource ./.;
  cargoLock.lockFile = ./Cargo.lock;

  # `rustPlatform` here is not the stock one -- flake.nix passes a toolchain
  # carrying the wasm32-wasip1 std, and the comment there has the several
  # reasons nixpkgs' own cannot be used.
  #
  # The build phase is spelled out because cargo-build-hook.sh hardcodes
  # `--target <the host>`; `CARGO_BUILD_TARGET` does not override it. Building
  # for the host is not merely wasted work either: zellij-utils pulls in isahc,
  # and so curl and openssl-sys, none of which is compiled for wasm and all of
  # which then want pkg-config and an openssl on the build machine.
  buildPhase = ''
    runHook preBuild
    cargo build --release --offline --target wasm32-wasip1
    runHook postBuild
  '';

  # Nothing here runs on the build machine: the tests that matter drive a live
  # zellij session, which no sandbox has.
  doCheck = false;

  # $out/bin for a file that is not executable, because that is where every
  # other nix-packaged zellij plugin puts its wasm and where a consumer will
  # look for it.
  installPhase = ''
    runHook preInstall
    install -Dm644 target/wasm32-wasip1/release/tile-mover.wasm \
      "$out/bin/tile-mover.wasm"
    runHook postInstall
  '';

  meta = {
    description = "Move live zellij panes between tabs from the command line";
    longDescription = ''
      zellij's plugin API can move a pane to another tab and its UI binds
      BreakPane, but no `zellij action` subcommand exposes it -- so a script
      holding a pane id cannot put that pane in another tab. tile-mover is a
      headless plugin that fills in the missing command: it takes one line over
      `zellij pipe` and answers with the destination tab id.
    '';
    homepage = "https://github.com/guttermonk/tile-mover";
    license = lib.licenses.mit;
    platforms = lib.platforms.unix;
  };
}
