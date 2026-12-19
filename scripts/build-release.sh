#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."

backend=${1:-auto}
builder=${2:-auto}
case "$backend" in
    auto|cpu|cuda) ;;
    *) printf 'error: backend must be auto, cpu, or cuda\n' >&2; exit 2 ;;
esac
case "$builder" in
    auto|local|docker) ;;
    *) printf 'error: builder must be auto, local, or docker\n' >&2; exit 2 ;;
esac

architectures=${CUDA_ARCHITECTURES:-}
if [[ $backend == auto || ( $backend == cuda && -z $architectures ) ]]; then
    devices=$(nvidia-smi --query-gpu=compute_cap --format=csv,noheader 2>/dev/null || true)
    detected=$(awk '/^[0-9]+\.[0-9]+$/ {gsub(/\./, ""); print}' <<< "$devices" | sort -u | paste -sd ';')
    if [[ $backend == auto ]]; then
        backend=cpu
        if [[ -n $detected || -n $architectures ]]; then backend=cuda; fi
    fi
    architectures=${architectures:-$detected}
fi

missing=()
if [[ $builder != docker ]]; then
    for tool in cargo cmake cc c++ make; do
        if ! command -v "$tool" >/dev/null; then missing+=("$tool"); fi
    done
    if [[ $(uname -s) == Linux ]]; then
        if ! command -v pkg-config >/dev/null; then
            missing+=(pkg-config)
        elif ! pkg-config --exists alsa; then
            missing+=('ALSA development files (alsa.pc)')
        fi
    fi
fi

cmake_args='-DGGML_NATIVE=OFF'
link_args=()
if [[ $backend == cuda ]]; then
    # PTX for Turing and newer if the build host has no visible GPU.
    architectures=${architectures:-75-virtual}
    if [[ ! $architectures =~ ^[0-9]+[a-z]?(-(real|virtual))?(\;[0-9]+[a-z]?(-(real|virtual))?)*$ ]]; then
        printf 'error: CUDA_ARCHITECTURES must be a semicolon-separated list of compute capabilities\n' >&2
        exit 2
    fi
    if [[ $builder != docker ]]; then
        toolkit=${CUDA_HOME:-${CUDA_PATH:-}}
        if [[ -z $toolkit ]]; then
            if nvcc=$(command -v nvcc); then
                toolkit=$(dirname -- "$(dirname -- "$(readlink -f -- "$nvcc")")")
            else
                toolkit=/usr/local/cuda
            fi
        fi
        if [[ ! -x $toolkit/bin/nvcc ]]; then missing+=(nvcc); fi
        cuda_libs=(cublas_static cublasLt_static cudart_static culibos)
        cuda_dirs=("$toolkit/lib64" "$toolkit/lib" "$toolkit/targets/$(uname -m)-linux/lib")
        # Keep CUDA libraries out of the ELF's runtime dependencies. Inference
        # uses one GPU, so it does not need inter-GPU collectives (NCCL).
        cmake_args+=" -DTRANSCRIBE_CUDA=ON -DGGML_STATIC=ON -DGGML_CUDA_NO_VMM=ON -DGGML_CUDA_NCCL=OFF"
        cmake_args+=" -DCMAKE_CUDA_ARCHITECTURES=$architectures"
        export CUDAToolkit_ROOT="$toolkit"
        # transcribe.cpp 0.6 does not include the CUDA archives in its link manifest.
        link_args=(-C 'link-arg=-Wl,--start-group')
        for lib in "${cuda_libs[@]}"; do
            archive="lib$lib.a"
            found=false
            for dir in "${cuda_dirs[@]}"; do
                if [[ -f $dir/$archive ]]; then
                    link_args+=(-C "link-arg=$dir/$archive")
                    found=true
                    break
                fi
            done
            if ! "$found"; then missing+=("$archive"); fi
        done
        link_args+=(-C 'link-arg=-Wl,--end-group')
    fi
fi

if ((${#missing[@]})); then
    printf 'Missing local build dependencies: %s\n' "${missing[*]}" >&2
    if [[ $builder == local ]]; then exit 1; fi
    builder=docker
fi

if [[ $builder == docker ]]; then
    if ! command -v docker >/dev/null; then
        printf 'error: install Docker with Buildx to use the container build\n' >&2
        exit 1
    fi
    printf 'Building %s release with Docker\n' "$backend" >&2
    BUILD_BACKEND=$backend CUDA_ARCHITECTURES=$architectures \
        docker buildx bake --file docker-compose.yml binary
else
    printf 'Building %s release locally\n' "$backend" >&2
    build_dir=${CARGO_TARGET_DIR:-target}/release-build/$backend
    TRANSCRIBE_CMAKE_ARGS="$cmake_args${TRANSCRIBE_CMAKE_ARGS:+ $TRANSCRIBE_CMAKE_ARGS}" \
        cargo rustc --locked --release --package cli --bin cohere-dictation \
        --target-dir "$build_dir" -- "${link_args[@]}"
    install -D -m 755 "$build_dir/release/cohere-dictation" dist/cohere-dictation
fi
printf 'Built dist/cohere-dictation\n'
