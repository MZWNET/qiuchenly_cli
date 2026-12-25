{pkgs, ...}: {
  languages.rust = {
    enable = true;
    channel = "nightly";
  };

  git-hooks.hooks = {
    rustfmt.enable = true;
    clippy.enable = true;
    alejandra = {
      enable = true;
      excludes = ["^Cargo\\.nix$"];
    };
  };

  packages = with pkgs; [
    crate2nix
    openssl
    pkg-config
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
    rustfmt --version
    clippy-driver --version
    rust-analyzer --version
    alejandra --version
    crate2nix --version
  '';
}
