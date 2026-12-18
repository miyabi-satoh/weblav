#!/bin/bash
set -euo pipefail

defaults write com.apple.finder FXPreferredViewStyle Nlsv
defaults write -g AppleShowAllExtensions -bool true
killall Finder || true
osascript -e 'tell application "System Settings" to quit' || true

echo admin | sudo -S -p '' true
sudo dnctl pipe 1 config bw 240Mbit/s
(cat /etc/pf.conf; echo 'dummynet out quick on lo0 proto tcp from any port 18370 to any pipe 1') | sudo tee /etc/pf.weblav-e2e.conf >/dev/null
sudo pfctl -E -f /etc/pf.weblav-e2e.conf

if [[ ${1:-} == --nas ]]; then
	mkdir -p ~/e2e-nas
	sudo launchctl enable system/com.apple.smbd
	sudo launchctl bootstrap system /System/Library/LaunchDaemons/com.apple.smbd.plist
	sudo sharing -a ~/e2e-nas -S weblav-e2e -n weblav-e2e
	sudo pwpolicy -u admin -sethashtypes SMB-NT on
	sudo dscl . -passwd /Users/admin admin admin
	nohup ~/bin/node e2e/macos-vm/smb-relay.mjs </dev/null >/dev/null 2>&1 &
	osascript -l JavaScript e2e/macos-vm/connect-nas.js
fi
