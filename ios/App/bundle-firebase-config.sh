#!/bin/sh
set -eu

source_plist="${SRCROOT:?}/App/GoogleService-Info.plist"
bundle_plist="${TARGET_BUILD_DIR:?}/${UNLOCALIZED_RESOURCES_FOLDER_PATH:?}/GoogleService-Info.plist"

# clear prior build output before reading optional configuration
rm -f "$bundle_plist"

# allow an unprovisioned app build
if [ ! -e "$source_plist" ]; then
    exit 0
fi

# validate syntax without echoing configuration contents
if [ ! -f "$source_plist" ] || ! plutil -lint -s -- "$source_plist" >/dev/null 2>&1; then
    printf '%s\n' 'error: invalid GoogleService-Info.plist in the iOS App directory' >&2
    exit 1
fi

# install the resource at the app bundle lookup path
install -m 0644 "$source_plist" "$bundle_plist"
