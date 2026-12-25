#!/bin/sh
# The relays share this loopback. The volumes expose SABnzbd's live files.
set -eu
# The instance's own ports come first in the file. News servers have ports too.
sed -n '/^port = /{s//127.0.0.1:/p;q;}' config/sabnzbd.ini > http-address
sed -n '/^https_port = /{s//127.0.0.1:/p;q;}' config/sabnzbd.ini > https-address
cat > marker

live-test --ignored --nocapture --skip instance_accepts_every_call
# This test shuts the instance down, so it runs last.
exec live-test --ignored --nocapture --exact instance_accepts_every_call
