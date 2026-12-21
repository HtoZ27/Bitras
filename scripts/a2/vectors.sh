LAYOUTS=("empty" "fr-afnor" "ara")

ref_file() {
    case "$1" in
        fr-afnor) printf 'fr_idle.png' ;;
        ara) printf 'ara_idle.png' ;;
        *) printf '%s.png' "$1" ;;
    esac
}
