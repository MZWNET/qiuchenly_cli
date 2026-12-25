{
  description = "A CLI reimplementation of the Qiuchenly App Store, written in Rust";

  nixConfig = {
    extra-substituters = ["https://nix-cache.service.mzwing.eu.org"];
    extra-trusted-public-keys = ["nix-cache.service.mzwing.eu.org-1:ZI+74ziFu8O5j5jSAz45VTPo09uLYH7O8F2dBYBQYsk="];
  };

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs = {nixpkgs, ...}: {
    # x86_64-darwin: dropped by nixpkgs 26.11
    packages.aarch64-darwin.default =
      nixpkgs.legacyPackages.aarch64-darwin.callPackage ./package.nix {};

    overlays.default = final: _prev: {
      qiuchenly-cli = final.callPackage ./package.nix {};
    };
  };
}
