# Runs the Rust workspace tests in a Linux Nix build sandbox, which has no /usr/bin.
#
#   nix-build tools/nix
{
  pkgs ? import (fetchTarball {
    url = "https://github.com/NixOS/nixpkgs/archive/4d32be5ef474bfdd57d7074c70e61e1f029b62af.tar.gz";
    sha256 = "1wdq7124rs9z7xj4qxwdh3m8lzn0gz407wv2q7vwx334wvdmisjl";
  }) { },
}:

let
  inherit (pkgs) lib;
  root = ../..;
  # perl starts each program of the conformance harness, kill stops it, and
  # the scripts of the cases and of the harness tests call cat, grep, sed, tr
  # and python3.
  harnessTools = [
    pkgs.coreutils
    pkgs.gnugrep
    pkgs.gnused
    pkgs.perl
    pkgs.procps
    pkgs.python3
  ];
in
pkgs.rustPlatform.buildRustPackage {
  pname = "weavon-workspace-tests";
  version = (lib.importTOML (root + "/Cargo.toml")).workspace.package.version;
  src = lib.cleanSourceWith {
    src = root;
    filter =
      path: type:
      lib.cleanSourceFilter path type
      && !(
        dirOf path == toString root
        && lib.elem (baseNameOf path) [
          "target"
          ".audit"
          ".local"
          ".weavon-cache"
        ]
      );
  };
  cargoLock.lockFile = root + "/Cargo.lock";
  # The commands of the c-abi-build and rust-tests checks of scripts/gate.py,
  # offline. The C ABI test links the static library that the build writes.
  buildPhase = ''
    runHook preBuild
    cargo build --frozen --package weavon-c
    runHook postBuild
  '';
  checkPhase = ''
    runHook preCheck
    cargo test --frozen --workspace --no-fail-fast
    runHook postCheck
  '';
  # The bash of stdenv has no programmable completion, which the completion
  # test needs. rustc links WebAssembly with the lld of its own LLVM.
  nativeCheckInputs = harnessTools ++ [
    pkgs.bashInteractive
    pkgs.curl
    pkgs.git
    pkgs.rustc.llvmPackages.lld
  ];
  env.WEAVON_HARNESS_PATH = lib.makeBinPath harnessTools;
  preCheck = ''
    if [ -e /usr/bin ]; then
      echo "tools/nix: /usr/bin exists, so the tests do not run in a Nix build sandbox" >&2
      exit 1
    fi
    # The sandbox sets HOME to a folder that does not exist.
    export HOME="$(mktemp -d)"
  '';
  installPhase = ''
    runHook preInstall
    touch "$out"
    runHook postInstall
  '';
  meta.platforms = lib.platforms.linux;
}
