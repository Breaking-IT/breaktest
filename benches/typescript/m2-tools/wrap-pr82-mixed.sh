#!/bin/bash
export BT_RX_DIR=/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m2/rx-pr82-mixed BT_RX_FROM=55 BT_RX_TO=107
exec env DYLD_INSERT_LIBRARIES=/private/tmp/claude-501/-Users-jvangaalen-git-breakingit-breaktest-rs/2535948f-483f-48a1-9166-131991cc73cc/scratchpad/m2/count2.dylib /Users/jvangaalen/git/breakingit/breaktest-rs/.claude/worktrees/bt-bench-cand/target-cli/release/bt "$@"
