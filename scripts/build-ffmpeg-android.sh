#!/usr/bin/env bash
# Compile FFmpeg (LGPL, bibliothèques partagées) pour Android arm64-v8a et
# armeabi-v7a, limité à ce dont le lecteur a besoin : démultiplexeurs,
# décodeurs audio, analyseurs, libswresample et le multiplexeur « spdif »
# (passthrough). À exécuter sous Linux, macOS ou WSL avec le NDK Linux/macOS.
#
#   export ANDROID_NDK_HOME=$HOME/Android/Sdk/ndk/27.2.12479018
#   ./scripts/build-ffmpeg-android.sh
set -euo pipefail

FFMPEG_VERSION="${FFMPEG_VERSION:-7.1.1}"
API="${ANDROID_API:-26}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/third_party/src"
OUT="$ROOT/third_party/ffmpeg"
JNILIBS="$ROOT/android/app/src/main/jniLibs"
NDK="${ANDROID_NDK_HOME:?Définissez ANDROID_NDK_HOME (NDK r26 ou plus récent)}"

case "$(uname -s)" in
    Linux*) HOST_TAG=linux-x86_64 ;;
    Darwin*) HOST_TAG=darwin-x86_64 ;;
    *) echo "Système hôte non pris en charge : utilisez Linux, macOS ou WSL." >&2; exit 1 ;;
esac
TOOLCHAIN="$NDK/toolchains/llvm/prebuilt/$HOST_TAG"
[ -d "$TOOLCHAIN" ] || { echo "Chaîne d'outils introuvable : $TOOLCHAIN" >&2; exit 1; }

mkdir -p "$SRC"
if [ ! -d "$SRC/ffmpeg-$FFMPEG_VERSION" ]; then
    echo "Téléchargement de FFmpeg $FFMPEG_VERSION…"
    curl -fL "https://ffmpeg.org/releases/ffmpeg-$FFMPEG_VERSION.tar.xz" -o "$SRC/ffmpeg.tar.xz"
    tar -xJf "$SRC/ffmpeg.tar.xz" -C "$SRC"
    rm "$SRC/ffmpeg.tar.xz"
fi

# Décodeurs audio uniquement (les pochettes sont décodées par Rust).
DECODERS="aac,aac_fixed,aac_latm,ac3,ac3_fixed,eac3,truehd,mlp,dca,alac,flac,wavpack,ape,tta,tak,\
mp1,mp1float,mp2,mp2float,mp3,mp3float,mp3adu,mp3adufloat,mp3on4,mp3on4float,opus,vorbis,\
wmav1,wmav2,wmapro,wmalossless,wmavoice,musepack7,musepack8,dsd_lsbf,dsd_lsbf_planar,dsd_msbf,\
dsd_msbf_planar,dst,shorten,als,atrac3,atrac3p,atrac9,cook,ra_144,ra_288,ralf,amrnb,amrwb,gsm,\
gsm_ms,qdm2,qdmc,nellymoser,comfortnoise,osq,speex,sipr,dfpwm,\
pcm_alaw,pcm_bluray,pcm_dvd,pcm_f16le,pcm_f24le,pcm_f32be,pcm_f32le,pcm_f64be,pcm_f64le,pcm_lxf,\
pcm_mulaw,pcm_s8,pcm_s8_planar,pcm_s16be,pcm_s16be_planar,pcm_s16le,pcm_s16le_planar,pcm_s24be,\
pcm_s24daud,pcm_s24le,pcm_s24le_planar,pcm_s32be,pcm_s32le,pcm_s32le_planar,pcm_s64be,pcm_s64le,\
pcm_sga,pcm_u8,pcm_u16be,pcm_u16le,pcm_u24be,pcm_u24le,pcm_u32be,pcm_u32le,pcm_vidc,\
adpcm_ima_wav,adpcm_ms,adpcm_ima_qt,adpcm_g722,adpcm_g726,adpcm_yamaha"

build_abi() {
    local ABI="$1" ARCH CPU CC_TRIPLE EXTRA_CFLAGS=""
    case "$ABI" in
        arm64-v8a)
            ARCH=aarch64; CPU=armv8-a; CC_TRIPLE=aarch64-linux-android ;;
        armeabi-v7a)
            ARCH=arm; CPU=armv7-a; CC_TRIPLE=armv7a-linux-androideabi
            EXTRA_CFLAGS="-mfpu=neon -mfloat-abi=softfp" ;;
        *) echo "ABI inconnue $ABI" >&2; exit 1 ;;
    esac
    local PREFIX="$OUT/$ABI"
    local BUILD="$SRC/build-$ABI"
    rm -rf "$BUILD"
    mkdir -p "$BUILD"
    pushd "$BUILD" > /dev/null
    echo "=== FFmpeg $FFMPEG_VERSION pour $ABI ==="
    "$SRC/ffmpeg-$FFMPEG_VERSION/configure" \
        --prefix="$PREFIX" \
        --target-os=android \
        --arch="$ARCH" \
        --cpu="$CPU" \
        --enable-cross-compile \
        --cc="$TOOLCHAIN/bin/${CC_TRIPLE}${API}-clang" \
        --cxx="$TOOLCHAIN/bin/${CC_TRIPLE}${API}-clang++" \
        --ar="$TOOLCHAIN/bin/llvm-ar" \
        --nm="$TOOLCHAIN/bin/llvm-nm" \
        --ranlib="$TOOLCHAIN/bin/llvm-ranlib" \
        --strip="$TOOLCHAIN/bin/llvm-strip" \
        --sysroot="$TOOLCHAIN/sysroot" \
        --extra-cflags="-O3 -fPIC $EXTRA_CFLAGS" \
        --extra-ldflags="-Wl,-z,max-page-size=16384" \
        --enable-shared --disable-static --enable-pic \
        --disable-programs --disable-doc --disable-debug \
        --disable-avdevice --disable-avfilter --disable-swscale --disable-postproc \
        --disable-network --disable-hwaccels --disable-indevs --disable-outdevs \
        --disable-encoders --disable-bsfs \
        --disable-muxers --enable-muxer=spdif \
        --disable-decoders --enable-decoder="$DECODERS" \
        --disable-protocols --enable-protocol=file,pipe,fd \
        --enable-demuxers --enable-parsers
    make -j"$(getconf _NPROCESSORS_ONLN 2>/dev/null || echo 4)"
    make install
    popd > /dev/null

    mkdir -p "$JNILIBS/$ABI"
    for lib in avformat avcodec avutil swresample; do
        cp -L "$PREFIX/lib/lib$lib.so" "$JNILIBS/$ABI/"
    done
}

build_abi arm64-v8a
build_abi armeabi-v7a
echo "FFmpeg prêt dans $OUT (copié dans $JNILIBS)."
