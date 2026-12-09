#!/usr/bin/env bash
# 组装 macOS .app / zip / dmg（在 Linux 上交叉编译后使用）
set -euo pipefail

ARCH="${1:-aarch64}"
VERSION="${2:-2.0.0}"
APP_NAME="信息类设备管理系统"
ROOT="/root/build/tauri"
DIST="$ROOT/dist"
BIN="$ROOT/target-mac/${ARCH}-apple-darwin/release/device-ledger"
APP="$DIST/mac-$ARCH/$APP_NAME.app"

[ -f "$BIN" ] || { echo "缺少二进制: $BIN"; exit 1; }
rm -rf "$DIST/mac-$ARCH"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/web"

cp "$BIN" "$APP/Contents/MacOS/device-ledger"
chmod 755 "$APP/Contents/MacOS/device-ledger"
cp -R "$ROOT/web/." "$APP/Contents/Resources/web/"
cp "$ROOT/src-tauri/icons/icon.icns" "$APP/Contents/Resources/icon.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>zh_CN</string>
  <key>CFBundleExecutable</key><string>device-ledger</string>
  <key>CFBundleIconFile</key><string>icon.icns</string>
  <key>CFBundleIdentifier</key><string>com.zhangsa.deviceledger</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSAppTransportSecurity</key>
  <dict>
    <key>NSAllowsArbitraryLoads</key><true/>
    <key>NSAllowsLocalNetworking</key><true/>
  </dict>
  <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict>
</plist>
PLIST

# ad-hoc 签名（Apple 芯片未签名 app 会提示“已损坏”）
if command -v rcodesign >/dev/null 2>&1; then
  rcodesign sign --binary-identifier com.zhangsa.deviceledger "$APP" >/dev/null
  echo "signed"
fi

cd "$DIST/mac-$ARCH"
zip -qry "$APP_NAME-$VERSION-macos-$ARCH.zip" "$APP_NAME.app"

# dmg
rm -rf dmgroot && mkdir dmgroot
cp -R "$APP_NAME.app" dmgroot/
ln -s /Applications dmgroot/Applications
printf '首次打开：右键点击图标 → 打开；如提示“已损坏”，在终端执行\n  xattr -dr com.apple.quarantine "/Applications/%s.app"\n' "$APP_NAME" > dmgroot/安装说明.txt
genisoimage -quiet -R -D -V "$APP_NAME" -o "$APP_NAME-$VERSION-$ARCH.dmg" dmgroot
rm -rf dmgroot
ls -lh
