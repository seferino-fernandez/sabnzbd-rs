#!/bin/sh
# The relays share this loopback. The volumes expose SABnzbd's live files.
set -eu
sed -n 's/^port = /127.0.0.1:/p' config/sabnzbd.ini > http-address
sed -n 's/^https_port = /127.0.0.1:/p' config/sabnzbd.ini > https-address
cat > marker
sed -n 's/^api_key = //p' config/sabnzbd.ini > api-key
test -s api-key

live-test --ignored --nocapture --skip all_calls_run_or_have_a_reason
# The ordered call table owns the tail of the run (eventually restart and shutdown).
exec live-test --ignored --nocapture --exact all_calls_run_or_have_a_reason
