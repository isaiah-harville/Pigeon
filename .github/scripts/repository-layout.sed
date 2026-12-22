# Rewrites the paths of the layout before the crates/, apps/ios/, and sdks/
# move (ADR 0021) to the current ones. check-version-bumps.sh applies it to
# file names and file contents, so a commit from before the move compares
# equal to the same files after it. Delete it once every component has
# published a version from the current layout.
s#(^|[^A-Za-z0-9_./-])Pigeon/PigeonClientSDK#\1sdks/swift#g
s#(^|[^A-Za-z0-9_./-])Pigeon/#\1apps/ios/#g
s#(^|[^A-Za-z0-9_./-])(pigeon-(core|mesh|client|ffi|relay|cli|e2e)/)#\1crates/\2#g
s#source=(pigeon-[a-z0-9]+),target=/src/#source=crates/\1,target=/src/crates/#g
s#"\.\./proto/relay#"../../proto/relay#g
s#\$\{SRCROOT\}/\.\.&quot;#${SRCROOT}/../..\&quot;#g
s#"\.\./\.\./(pigeon-(core|ffi))/#"../../crates/\1/#g
s#"\.\./\.\./pigeon-\*/#"../../crates/*/#g
