#!/usr/bin/env bash
# Copyright lowRISC contributors (OpenTitan project).
# Copyright Mark Hayter.
# Licensed under the Apache License, Version 2.0, see LICENSE for details.
# SPDX-License-Identifier: Apache-2.0

# A wrapper around lint_hjson_style.py, used for CI.
# Copied (and modified) from ci/scripts/whitespace.sh.
#
# Expects a single argument, which is the pull request's target branch
# (usually "main").
#
# Findings are only a warning: most existing files have some, so a changed line
# can be right for the file that it is in.

set -e

if [ $# != 1 ]; then
    echo >&2 "Usage: hjson-style.sh <tgt-branch>"
    exit 1
fi
tgt_branch="$1"

merge_base="$(git merge-base "origin/$tgt_branch" HEAD)" || {
    echo >&2 "Failed to find fork point for origin/$tgt_branch."
    exit 1
}
echo "Checking style on lines of Hjson files changed since $merge_base"

files="$(git diff --name-only --diff-filter=ACMRTUXB "$merge_base" -- \
        '*.hjson' \
        '*.hjson.tpl' \
        ':!*autogen*' \
        ':!*/vendor/*' \
        ':!*.lock.hjson')"
if [ -z "$files" ]; then
    exit 0
fi

mapfile -t file_list <<< "$files"
findings="$(util/lint_hjson_style.py --exit-zero --changed-since "$merge_base" \
        "${file_list[@]}")" || {
    echo -n "::error::"
    echo "Hjson style check failed to run."
    exit 1
}
if [ -n "$findings" ]; then
    echo "$findings"
    echo -n "::warning::"
    echo "Hjson style findings. Please check the lines above, see util/lint_hjson_style.py --help."
fi
