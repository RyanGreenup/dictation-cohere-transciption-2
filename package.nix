{
  lib,
  rustPlatform,
  config,
  cmake,
  makeWrapper,
  pipewire,
  pulseaudio,
  runtimeShell,
  versionCheckHook,
  cudaSupport ? config.cudaSupport,
  cudaPackages,
  autoAddDriverRunpath,
}:

let
  inherit (cudaPackages)
    backendStdenv
    cccl
    cuda_cudart
    cuda_nvml_dev
    cuda_nvcc
    libcublas
    ;
  buildRustPackage =
    if cudaSupport then
      rustPlatform.buildRustPackage.override { stdenv = backendStdenv; }
    else
      rustPlatform.buildRustPackage;
  manifest = lib.importTOML ./Cargo.toml;
in
buildRustPackage (finalAttrs: {
  pname = "cohere-dictation";
  inherit (manifest.workspace.package) version;

  __structuredAttrs = true;
  strictDeps = true;

  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [
      ./Cargo.toml
      ./Cargo.lock
      ./crates
    ];
  };

  cargoLock.lockFile = ./Cargo.lock;
  cargoBuildFlags = [ "--package=cli" ];
  nativeBuildInputs = [
    cmake
    makeWrapper
  ]
  ++ lib.optionals cudaSupport [
    autoAddDriverRunpath
    cuda_nvcc
  ];
  buildInputs = lib.optionals cudaSupport [
    cccl
    cuda_cudart
    cuda_nvml_dev.include
    libcublas
  ];

  env.TRANSCRIBE_CMAKE_ARGS = lib.concatStringsSep " " (
    [ "-DGGML_NATIVE=OFF" ]
    ++ lib.optionals cudaSupport [
      "-DTRANSCRIBE_CUDA=ON"
      "-DGGML_CUDA_NO_VMM=ON"
      "-DGGML_CUDA_NCCL=OFF"
      "-DCMAKE_CUDA_ARCHITECTURES=${cudaPackages.flags.cmakeCudaArchitecturesString}"
    ]
  );

  # transcribe.cpp 0.6 leaves the CUDA libraries out of its Rust link manifest.
  # The Nix build takes these libraries from its runtime closure.
  RUSTFLAGS = lib.optionals cudaSupport [
    "-Clink-arg=${lib.getLib libcublas}/lib/libcublas.so"
    "-Clink-arg=${lib.getLib libcublas}/lib/libcublasLt.so"
    "-Clink-arg=${lib.getLib cuda_cudart}/lib/libcudart.so"
  ];

  postPatch = ''
    substituteInPlace crates/cli/tests/cli.rs \
      --replace-fail '#!/bin/sh' '#!${runtimeShell}'
  '';

  preBuild = ''
    # Keep AWS-LC vendored despite the Cargo setup hook's system-library default.
    export AWS_LC_SYS_USE_SYSTEM=0
  '';

  postInstall = ''
    wrapProgram "$out/bin/${finalAttrs.meta.mainProgram}" \
      --suffix PATH : ${
        lib.makeBinPath [
          pipewire
          pulseaudio
        ]
      }
  '';

  nativeInstallCheckInputs = [ versionCheckHook ];
  doInstallCheck = true;

  meta = {
    description = "Record and transcribe speech locally";
    mainProgram = "cohere-dictation";
    platforms = lib.platforms.linux;
  };
})
