#!/bin/bash
# Check that EVENTS.md matches the #[contractevent] definitions in source files

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(dirname "$SCRIPT_DIR")"
EVENTS_MD="$REPO_ROOT/EVENTS.md"

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
NC='\033[0m' # No Color

echo "Checking EVENTS.md against #[contractevent] definitions..."

# Extract event names from EVENTS.md
# Format: "#### EventName" at start of line
md_events=$(grep -E '^###? ?\[[a-z-]+\]' "$EVENTS_MD" | sed -E 's/^###? ?\[?([a-z-]+)\]?.*/\1/' | sort -u)

# Extract event names from source files
src_events=$(grep -r '#\[contractevent\]' "$REPO_ROOT/contracts" --include="*.rs" -A5 | \
    grep '^pub struct ' | sed 's/^pub struct \([A-Za-z_][A-Za-z0-9_]*\).*/\1/' | sort -u)

# Convert to comparable format (lowercase with underscores)
md_event_names=$(echo "$md_events" | tr '[:upper:]' '[:lower:]')
src_event_names=$(echo "$src_events" | tr '[:upper:]' '[:lower:]')

# Find events in source but not in docs
missing_from_docs=$(comm -23 <(echo "$src_event_names") <(echo "$md_event_names"))

# Find events in docs but not in source
missing_from_source=$(comm -13 <(echo "$src_event_names") <(echo "$md_event_names"))

errors=0

if [ -n "$missing_from_docs" ]; then
    echo -e "${RED}ERROR: Events defined in source but not documented in EVENTS.md:${NC}"
    echo "$missing_from_docs"
    errors=$((errors + 1))
fi

if [ -n "$missing_from_source" ]; then
    echo -e "${RED}ERROR: Events documented in EVENTS.md but not defined in source:${NC}"
    echo "$missing_from_source"
    errors=$((errors + 1))
fi

if [ $errors -eq 0 ]; then
    echo -e "${GREEN}SUCCESS: All events are documented correctly.${NC}"
    exit 0
else
    echo -e "${RED}Found $errors issue(s). Please update EVENTS.md.${NC}"
    exit 1
fi
