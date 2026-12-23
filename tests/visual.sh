#!/bin/sh
set -eu
visual() {
    uv run --no-project --with pyte --with pexpect python tests/visual_test.py --wait 3000 "$@"
}
visual --assert-min 1
visual --query best-pr --assert-min 1 --assert-no-text "File not found"
visual --query /best-pr --assert-min 1
visual --keys ctrl-t --assert-text 'prompt>'
visual --cols 80 --assert-text '^t mode'
visual --keys ctrl-t docker --assert-text 'prompt>' --assert-count 2
visual --keys ctrl-s ctrl-s docker --assert-text '[cx]' --assert-count 0
visual --keys ctrl-b ctrl-g --assert-count 1 --assert-text '★'
visual --keys ctrl-d --assert-text '[today]'
visual --keys ctrl-p --assert-text '[#1]' --assert-min 1
