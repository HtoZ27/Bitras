#!/bin/bash
# Session init -- run this at the start of every agent session
# Verifies git state, checks for history loss, validates expectations

set -e

SCRIPT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$SCRIPT_DIR"

echo "=== Session Init ==="
echo ""

# 1. Check for unexpected state changes since last session
echo "[1] Reflog check (recent HEAD changes):"
git reflog -5 --date=short --format="%C(auto)%h %gd %s" 2>/dev/null | head -5
echo ""

# 2. Check current HEAD
HEAD_HASH=$(git rev-parse HEAD 2>/dev/null)
HEAD_MSG=$(git log -1 --format="%s" 2>/dev/null)
echo "[2] Current HEAD: ${HEAD_HASH:0:7} — $HEAD_MSG"
echo ""

# 3. Check if there are uncommitted changes
if [ -n "$(git status --porcelain)" ]; then
    echo "[3] WARNING: Working tree has uncommitted changes:"
    git status --short
    echo ""
    echo "  Consider 'git stash' before starting to avoid conflicts."
    echo ""
else
    echo "[3] Working tree: clean"
    echo ""
fi

# 4. Check what branch we're on
BRANCH=$(git symbolic-ref HEAD 2>/dev/null | sed 's/refs\/heads\///')
echo "[4] Branch: $BRANCH"
if [ "$BRANCH" = "master" ]; then
    echo "  NOTE: You are on master. Only the repository owner should merge here."
    echo "  If you are an agent, work on your own branch (agent-*)."
fi
echo ""

# 5. Check for recent reset events (possible history loss)
RECENT_RESETS=$(git reflog -20 --format="%gs" 2>/dev/null | grep -c "reset: moving")
if [ "$RECENT_RESETS" -gt 0 ]; then
    echo "[5] NOTE: $RECENT_RESETS recent reset(s) found in reflog."
    echo "  If you did not perform these, your commits may have been lost."
    echo "  To recover: git reflog to find lost commits, then git reset --hard <hash>"
    echo ""
fi

# 6. Verify SESSION.md matches HEAD
if [ -f SESSION.md ]; then
    SESSION_HEAD=$(grep -oP '\*\*HEAD\*\*: \K[^\s]+' SESSION.md 2>/dev/null || echo "not found")
    if [ "$SESSION_HEAD" != "not found" ] && [ "${HEAD_HASH:0:7}" != "$SESSION_HEAD" ]; then
        SHORT_HASH=$(echo "$SESSION_HEAD" | head -c 7)
        echo "[6] WARNING: SESSION.md reports HEAD at $SHORT_HASH but current HEAD is ${HEAD_HASH:0:7}."
        echo "  The SESSION.md may be outdated. Update it with the current HEAD."
    else
        echo "[6] SESSION.md HEAD: matches current HEAD"
    fi
fi

echo ""
echo "=== Session ready ==="
