set -eu
export LC_ALL=C
cwd=$1
name=$2
alternate=$3
mode=$4
limit=$5
block=$6
offset=$7
resolve() {
    case $1 in
        /*) file=$1 ;;
        '~/'*) file=$HOME/${1#??} ;;
        *)
            case $cwd in
                /*) file=$cwd/$1 ;;
                '~') file=$HOME/$1 ;;
                '~/'*) file=$HOME/${cwd#??}/$1 ;;
                *) echo 'relative path needs the remote cwd' >&2; exit 2 ;;
            esac ;;
    esac
}
resolve "$name"
if [ ! -e "$file" ] && [ -n "$alternate" ]; then resolve "$alternate"; fi
if [ ! -f "$file" ]; then echo 'not a regular file or path unavailable' >&2; exit 2; fi
exec 3<"$file"
fd=/proc/self/fd/3
stamp() { stat -Lc '%s|%d|%i|%y|%z' -- "$fd"; }
before=$(stamp)
size=${before%%|*}
if [ "$mode" = binary ] && { [ "$size" -eq 0 ] || [ "$size" -gt "$limit" ]; }; then
    printf '%s\n' "$before"
    exit 0
fi
printf '%s\n' "$before"
case "$mode" in
    stat) exit 0 ;;
    binary|read)
        if [ "$offset" = 0 ]; then
            checksum=$(head -c "$limit" "$fd" | sha256sum)
            printf '%s\n' "${checksum%% *}"
        fi
        dd if="$fd" bs="$block" skip="$offset" count=1 iflag=fullblock status=none ;;
    *) exit 2 ;;
esac
if [ "$before" != "$(stamp)" ]; then echo 'remote file changed during read' >&2; exit 2; fi
