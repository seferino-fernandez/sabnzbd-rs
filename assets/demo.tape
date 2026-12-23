# Demo GIF for the README.
#
# Regenerate with `vhs assets/demo.tape` from the repository root, against the
# throwaway SABnzbd that `rig/rig.sh up` starts. Add its news server with
#
#   sabnzbd instance-config save-server fakenews --host fakenews --port 1119 \
#     --connections 2 --no-tls --enabled --yes
#
# Copy the rig's small.nzb and slow-alpha.nzb from rig/.state/nzb to a directory
# as alpine-standard-3.23.0-x86_64.nzb and debian-13.2.0-amd64-netinst.nzb.
# Export DEMO_NZBS (that directory), SABNZBD_BASE_URL and SABNZBD_API_KEY.

Output assets/demo.gif

Require sabnzbd
Require jq

Set Shell "bash"
Set FontSize 14
Set Width 1320
Set Height 380
Set Padding 24
Set TypingSpeed 40ms
Set Theme "Catppuccin Mocha"

Hide
Type `cd "$DEMO_NZBS" && export PS1='$ ' && clear`
Enter
Show

Type "sabnzbd add alpine-standard-3.23.0-x86_64.nzb"
Sleep 500ms
Enter
Sleep 2s

Type "sabnzbd add debian-13.2.0-amd64-netinst.nzb --priority high"
Sleep 500ms
Enter
Sleep 3s

Hide
Type "clear"
Enter
Show
Type `sabnzbd queue list -o json | jq '.jobs[] | {name, status, priority, percentage}'`
Sleep 500ms
Enter
Sleep 4s

Hide
Type "clear"
Enter
Show
Type "sabnzbd queue pause --for 10m"
Sleep 500ms
Enter
Sleep 2s

Type "sabnzbd queue resume"
Sleep 500ms
Enter
Sleep 2s

Hide
Type "clear"
Enter
Show
Type "sabnzbd history list"
Sleep 500ms
Enter
Sleep 3s

Type "sabnzbd servers statistics"
Sleep 500ms
Enter
Sleep 5s
