#!/usr/bin/env bash
# Build do SkyRust v2.2: Rust (arm64) + casca Java mínima + Shizuku -> APK assinado.
# Uso: ./build.sh   (gera ~/workspace/SkyRust-v2.2.apk)
set -euo pipefail
cd "$(dirname "$0")"

export PATH="$HOME/.cargo/bin:$HOME/jdk17/bin:$PATH"
export JAVA_HOME="$HOME/jdk17"
NDK_BIN="$HOME/android-sdk/ndk/27.2.12479018/toolchains/llvm/prebuilt/linux-x86_64/bin"
BT="$HOME/android-sdk/build-tools/34.0.0"
JAR="$HOME/android-sdk/platforms/android-34/android.jar"
OUT="$HOME/workspace/SkyRust-v2.2.apk"
SHIZUKU_VERSION="13.1.5"

# ring (TLS) precisa do clang do NDK para o alvo Android.
export CC_aarch64_linux_android="$NDK_BIN/aarch64-linux-android30-clang"
export AR_aarch64_linux_android="$NDK_BIN/llvm-ar"
export CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER="$NDK_BIN/aarch64-linux-android30-clang"

echo "== Shizuku API $SHIZUKU_VERSION (Maven Central, com cache local) =="
mkdir -p libs
for artifact in api provider aidl shared; do
  aar="libs/shizuku-$artifact-$SHIZUKU_VERSION.aar"
  if [ ! -f "$aar" ]; then
    curl -sL --fail -o "$aar" \
      "https://repo1.maven.org/maven2/dev/rikka/shizuku/$artifact/$SHIZUKU_VERSION/$artifact-$SHIZUKU_VERSION.aar"
  fi
  ls -lh "$aar"
done

echo "== Rust (aarch64-linux-android, release) =="
cargo build --release --target aarch64-linux-android --lib
SO="target/aarch64-linux-android/release/libskyrust.so"
ls -lh "$SO"

echo "== Casca Java + AIDL + Shizuku =="
rm -rf build
mkdir -p build/classes build/dex build/lib/arm64-v8a build/aidl-gen build/shizuku-api build/shizuku-provider build/shizuku-aidl build/shizuku-shared
unzip -o -q "libs/shizuku-api-$SHIZUKU_VERSION.aar" classes.jar -d build/shizuku-api
unzip -o -q "libs/shizuku-provider-$SHIZUKU_VERSION.aar" classes.jar -d build/shizuku-provider
unzip -o -q "libs/shizuku-aidl-$SHIZUKU_VERSION.aar" classes.jar -d build/shizuku-aidl
unzip -o -q "libs/shizuku-shared-$SHIZUKU_VERSION.aar" classes.jar -d build/shizuku-shared
"$BT/aidl" --lang=java -I shell -o build/aidl-gen \
  shell/com/amocoelhos/skyrust/ISkyShell.aidl
javac -encoding UTF-8 -source 8 -target 8 -bootclasspath "$JAR" \
  -cp "build/shizuku-api/classes.jar:build/shizuku-provider/classes.jar:build/shizuku-aidl/classes.jar:build/shizuku-shared/classes.jar" \
  -d build/classes \
  build/aidl-gen/com/amocoelhos/skyrust/ISkyShell.java \
  shell/com/amocoelhos/skyrust/GpuCanvas.java \
  shell/com/amocoelhos/skyrust/Shell.java \
  shell/com/amocoelhos/skyrust/SkyShellService.java
"$BT/d8" --lib "$JAR" --min-api 30 --output build/dex \
  build/classes/com/amocoelhos/skyrust/*.class \
  build/shizuku-api/classes.jar \
  build/shizuku-provider/classes.jar \
  build/shizuku-aidl/classes.jar \
  build/shizuku-shared/classes.jar

echo "== Pacote =="
"$BT/aapt2" compile --dir res -o build/compiled.zip
"$BT/aapt2" link -o build/unsigned.apk -I "$JAR" \
  --manifest AndroidManifest.xml -A assets build/compiled.zip
cp "$SO" build/lib/arm64-v8a/libskyrust.so
(cd build/dex && zip -q ../unsigned.apk classes.dex)
(cd build && zip -q -0 unsigned.apk lib/arm64-v8a/libskyrust.so)
"$BT/zipalign" -f -p 4 build/unsigned.apk build/aligned.apk

echo "== Assinatura (mesma chave da v1) =="
if [ ! -f skyrust.jks ]; then
  if [ ! -f .keystore-pass ]; then
    head -c 24 /dev/urandom | base64 > .keystore-pass
    chmod 600 .keystore-pass
  fi
  keytool -genkeypair -keystore skyrust.jks -alias skyrust \
    -keyalg RSA -keysize 2048 -validity 10000 \
    -storepass "$(cat .keystore-pass)" -keypass "$(cat .keystore-pass)" \
    -dname "CN=SkyRust, O=Amocoelhos, C=BR" >/dev/null
fi
KS_PASS="$(cat .keystore-pass)" "$BT/apksigner" sign --ks skyrust.jks --ks-key-alias skyrust \
  --ks-pass env:KS_PASS --key-pass env:KS_PASS \
  --out "$OUT" build/aligned.apk
"$BT/apksigner" verify --verbose --print-certs "$OUT"
ls -lh "$OUT"
