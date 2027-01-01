#!/bin/sh
set -eu
repo=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
mdk=${1:?directory containing the pinned MDK archive}

for patch in \
    cold-hydration \
    selected-cold-hydration \
    selected-runtime \
    readonly-deferred-accounting \
    live-buffered-replay \
    account-welcome-scope \
    replacement-supersession \
    live-refused-repair \
    scoped-group-create \
    owned-ingress \
    removed-ring \
    active-deferred-accounting \
    staged-welcome-selection \
    terminal-deferred-retirement \
    candidate-peel-commit-selection \
    pinned-send-refusal-observation \
    mwg5-convergence-clock
do
    path="$repo/probes/marmot-phase3/$patch.patch"
    git -C "$mdk" apply "$path"
    digest=$(shasum -a 256 "$path")
    printf 'mdk_patch=%s %s\n' "${digest%% *}" "$patch.patch"
done
