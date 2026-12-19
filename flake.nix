{
  description = "Record and transcribe speech locally on Linux";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forAllSystems = lib.genAttrs systems;
      pkgsFor = system: nixpkgs.legacyPackages.${system};
      cudaPkgsFor =
        system:
        import nixpkgs {
          inherit system;
          config = {
            allowUnfreePredicate = (pkgsFor system)._cuda.lib.allowUnfreeCudaPredicate;
            cudaCapabilities = [ "8.9" ];
          };
        };
    in
    {
      overlays.default = final: _prev: {
        cohere-dictation = final.callPackage ./package.nix { };
      };

      packages = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
          cudaPkgs = cudaPkgsFor system;
          cpu = pkgs.callPackage ./package.nix { cudaSupport = false; };
        in
        {
          inherit cpu;
          default = cpu;
          cuda = cudaPkgs.callPackage ./package.nix {
            cudaSupport = true;
            cudaPackages = cudaPkgs.cudaPackages_12;
          };
        }
      );

      devShells = forAllSystems (
        system:
        let
          pkgs = pkgsFor system;
        in
        {
          default = pkgs.mkShell {
            inputsFrom = [ self.packages.${system}.cpu ];
            packages = with pkgs; [
              cargo
              clippy
              just
              rust-analyzer
              rustc
              rustfmt
            ];
            env.RUST_SRC_PATH = pkgs.rustPlatform.rustLibSrc;
          };
        }
      );

      checks = forAllSystems (system: {
        build = self.packages.${system}.cpu;
        inherit (self.packages.${system}) cuda;
      });

      formatter = forAllSystems (system: (pkgsFor system).nixfmt-tree);
    };
}
