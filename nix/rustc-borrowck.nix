# Fork of rustc that delays some of `CleanupPostBorrowck`'s work til after
# elaborate MIR.
{ lib
, stdenv
, fetchurl
, rustc
, bootstrapToolchain
, symlinkJoin
}:

let
  # Bootstrap copies stage0's libraries into a sysroot whose rustc-src points
  # at the checkout. Including rustc-dev here would overwrite our patched
  # sources with the upstream compiler sources.
  bootstrap = bootstrapToolchain.override { extensions = [ ]; targets = [ ]; };
  # Keep this source in sync with rust-toolchain and rustc-tests.nix. The
  # release source archive includes the submodules and vendored Cargo
  # dependencies.
  compiler = (rustc.unwrapped.override {
    rustc = bootstrap // {
      inherit (rustc) targetPlatforms targetPlatformsWithHostTools badTargetPlatforms;
    };
    cargo = bootstrap;
    rustfmt = bootstrap;
    enableRustcDev = true;
  }).overrideAttrs (old: {
    version = "1.100.0-nightly-borrowck-elaborated";
    src = fetchurl {
      url = "https://static.rust-lang.org/dist/2026-09-17/rustc-nightly-src.tar.xz";
      sha256 = "37fc2a5aa1bab64230664e05452c8376644dec70fda2b50eda1bdf42cf614db4";
      passthru.isReleaseTarball = true;
    };
    patches = (old.patches or [ ]) ++ [ ./rustc-preserve-borrowck.patch ];
    configureFlags = builtins.filter
      (flag: !(lib.hasPrefix "--release-channel=" flag
        || lib.hasPrefix "--tools=" flag
        || lib.hasPrefix "--target=" flag))
      old.configureFlags ++ [
      "--release-channel=nightly"
      "--target=${stdenv.hostPlatform.rust.rustcTargetSpec}"
      "--enable-extended"
      "--tools=rustc,rustdoc,clippy,miri,cargo-miri,src,rust-analyzer"
      "--disable-docs"
      "--set=build.description=charon-preserve-borrowck"
      # Bootstrapping with the pinned nightly can invalidate lint expectations
      # written for rustc's older, upstream stage0 compiler.
      "--set=rust.deny-warnings=false"
      "--set=rust.download-rustc=false"
      "--set=llvm.download-ci-llvm=false"
    ];
  });
in
symlinkJoin {
  name = "rust-borrowck-elaborated";
  # Keep uptream cargo and rustfmt; tools that link against rustc-dev use the
  # forked toolchain.
  paths = [ compiler ];
  postBuild = ''
    ln -s ${bootstrapToolchain}/bin/cargo $out/bin/cargo
    ln -s ${bootstrapToolchain}/bin/rustfmt $out/bin/rustfmt
    ln -s ${bootstrapToolchain}/bin/cargo-fmt $out/bin/cargo-fmt
  '';
  passthru = {
    inherit compiler;
  };
}
