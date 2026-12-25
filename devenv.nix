{pkgs, ...}: {
  languages = {
    nix.enable = true;
    shell.enable = true;
    rust = {
      enable = true;
      channel = "nightly";
      components = [
        "rustc"
        "cargo"
        "clippy"
        "rustfmt"
        "rust-analyzer"
        "rust-src"
      ];
      targets = [
        "aarch64-apple-darwin"
        "x86_64-apple-darwin"
      ];
      cranelift.enable = pkgs.stdenv.hostPlatform.isLinux;
      mold.enable = pkgs.stdenv.hostPlatform.isLinux;
    };
  };

  git-hooks.hooks = {
    alejandra = {
      enable = true;
      excludes = ["^Cargo\\.nix$"];
    };
    statix = {
      enable = true;
      excludes = ["^Cargo\\.nix$"];
    };
    deadnix = {
      enable = true;
      excludes = ["^Cargo\\.nix$"];
    };
    rustfmt.enable = true;
    clippy.enable = true;
  };

  packages = with pkgs; [
    actionlint
    alejandra
    cargo-nextest
    cargo-pretty
    crate2nix
    deadnix
    sccache
    statix
  ];

  files = let
    mcpServers.devenv = {
      command = "devenv";
      args = ["mcp"];
    };
  in {
    ".mcp.json".json = {inherit mcpServers;};
    ".agents/plugins/devenv/plugin.json".json.name = "devenv";
    ".agents/plugins/devenv/mcp_config.json".json = {inherit mcpServers;};
  };

  enterTest = ''
    rustc --version
    cargo --version
    cargo nextest --version
    sccache --version
    which cargo-pretty
    crate2nix --version
    rustfmt --version
    clippy-driver --version
    rust-analyzer --version
    alejandra --version
    statix --version
    deadnix --version
    actionlint -version
  '';
}
