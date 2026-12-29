{
  description = "Move live zellij panes between tabs from the command line";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

    # The one thing nixpkgs cannot supply. A zellij plugin is wasm, and
    # nixpkgs' rustc has no wasm32-wasip1 std -- it fails with "can't find
    # crate for `core`". Two nixpkgs-only routes were tried and both dead-end:
    #
    #   * `pkgsCross.wasi32` has the std, but its cargo config pins the linker
    #     to a clang wrapper, and rustc's wasm-ld flavor hands that wrapper
    #     wasm-ld's own flags (--export, --stack-first) to reject one by one.
    #     Forcing `-C linker-flavor=gcc` does link, and produces a wasm zellij
    #     rejects: "missing required exported function 'load'", because the
    #     --export flags do not survive the translation.
    #   * Plain `rustPlatform` with `CARGO_BUILD_TARGET` ignores it:
    #     cargo-build-hook.sh passes `--target @rustcTargetSpec@` from the
    #     stdenv, which is always the host.
    #
    # fenix follows nixpkgs below, so a consumer's own `nixpkgs.follows` still
    # reaches all the way down.
    fenix = {
      url = "github:nix-community/fenix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs =
    { self, nixpkgs, fenix }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];
      forAllSystems = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});

      # cargo and rustc for this machine, plus the wasm target's std. Stable,
      # not nightly: nothing here needs an unstable feature.
      rustPlatformFor =
        pkgs:
        let
          fnx = fenix.packages.${pkgs.stdenv.hostPlatform.system};
          toolchain = fnx.combine [
            fnx.stable.cargo
            fnx.stable.rustc
            fnx.targets.wasm32-wasip1.stable.rust-std
          ];
        in
        pkgs.makeRustPlatform {
          cargo = toolchain;
          rustc = toolchain;
        };
    in
    {
      packages = forAllSystems (pkgs: rec {
        tile-mover = pkgs.callPackage ./package.nix {
          rustPlatform = rustPlatformFor pkgs;
        };
        default = tile-mover;
      });

      overlays.default = final: _prev: {
        tile-mover = final.callPackage ./package.nix {
          rustPlatform = rustPlatformFor final;
        };
      };

      # No `apps` output. The build product is a .wasm that only zellij can run,
      # so there is nothing here `nix run` could sensibly launch.

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = [
            (rustPlatformFor pkgs).rust.cargo
            pkgs.clippy
            pkgs.rustfmt
            # The session to test against. Every claim in the README about what
            # a move preserves was checked by driving one of these from a
            # script, which is the only way to check any of it.
            pkgs.zellij
          ];
        };
      });
    };
}
