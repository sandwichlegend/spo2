#!/bin/sh
# Fails if something that is about to be public holds private details of whoever runs this.
#
#   bundle/leaks.sh commits HEAD       what GitHub doesn't have yet: changes, messages and authors
#   bundle/leaks.sh files dist/...     built files
set -eu

# Read here, as an included file can depend on the folder.
email=$(git config --global --includes user.email || true)

case "${1-}" in
commits)
    shift
    folder=$(mktemp -d)
    trap 'rm -rf "$folder"' EXIT
    commits=$(git rev-list "$@" --not --remotes=origin)
    for commit in $commits; do
        {
            git log -1 --format='%an %ae %cn %ce%n%B' "$commit"
            # Only what a commit adds, so one that takes a leak out passes.
            git show --format= --text --unified=0 "$commit" | grep -a '^+' || true
        } > "$folder/$commit"
    done
    cd "$folder"
    set -- .
    ;;
files) shift ;;
*)
    echo "usage: bundle/leaks.sh commits <commit>... | files <path>..." >&2
    exit 2
    ;;
esac

leaks=0
# look <what it is> <grep flag> <pattern> <path>...
look() {
    what=$1 flag=$2 pattern=$3
    shift 3
    # Names where it is but not the text, which may end up in a log.
    status=0
    where=$(grep -rlai "$flag" -e "$pattern" -- "$@") || status=$?
    [ "$status" -le 1 ] || exit 2
    if [ -n "$where" ]; then
        echo "Found $what in:" >&2
        echo "$where" | sed 's/^/  /' >&2
        leaks=1
    fi
}

look "your home folder" -F "$HOME" "$@"
look "this computer's name" -Fw "$(hostname -s)" "$@"
look "a private key or token" -E '-----BEGIN [A-Z ]*PRIVATE KEY-----|AuthKey_[A-Z0-9]{10}|gh[opsur]_[A-Za-z0-9]{36}|github_pat_[A-Za-z0-9_]{22}' "$@"
case $email in
'' | *@users.noreply.github.com) ;;
*) look "your email address" -F "$email" "$@" ;;
esac
exit $leaks
