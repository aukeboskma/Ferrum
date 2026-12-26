#!/usr/bin/env bash
# The old name of setup-manage.sh. The page of a management VM that is not up to date yet still starts this one.
exec "$(dirname "${BASH_SOURCE[0]}")/setup-manage.sh" "$@"
