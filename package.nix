{
  lib,
  pkgs,
  makeWrapper,
  aria2,
}: let
  workspaceCrates = builtins.attrNames cargoNix.workspaceMembers;
  workspaceSrc = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.lock
      ./Cargo.toml
      ./crates
    ];
  };
  cargoNix = import ./Cargo.nix {
    inherit pkgs;
    defaultCrateOverrides =
      pkgs.defaultCrateOverrides
      // {
        # The system aws-lc and SQLite break the build, so keep the vendored ones
        aws-lc-sys = _: {};
        libsqlite3-sys = _: {};
      }
      // lib.genAttrs workspaceCrates (
        name: attrs:
          {
            RUSTC_BOOTSTRAP = 1;
            src = "${workspaceSrc}/crates/${name}";
          }
          // lib.optionalAttrs (name == "qiuchenly-cli") {
            extraRustcOpts = (attrs.extraRustcOpts or []) ++ ["-Zon-broken-pipe=kill"];
          }
      );
  };
in
  cargoNix.workspaceMembers."qiuchenly-cli".build.overrideAttrs (old: {
    name = "qiuchenly-cli-${(lib.importTOML ./Cargo.toml).workspace.package.version}";

    # buildRustCrate's split "lib" output and the binary reference each other, a cycle Nix rejects
    outputs = ["out"];
    outputDev = ["out"];
    installPhase = ''
      runHook preInstall
      mkdir -p $out/bin
      cp -rP target/bin/* $out/bin/
      runHook postInstall
    '';

    nativeBuildInputs = (old.nativeBuildInputs or []) ++ [makeWrapper];
    postFixup = ''
      wrapProgram $out/bin/qiuchenly \
        --prefix PATH : ${lib.makeBinPath [aria2]}
    '';

    meta =
      old.meta
      // {
        description = "A CLI reimplementation of the Qiuchenly App Store, written in Rust";
        homepage = "https://github.com/MZWNET/qiuchenly_cli";
        mainProgram = "qiuchenly";
        platforms = lib.platforms.darwin;
      };
  })
