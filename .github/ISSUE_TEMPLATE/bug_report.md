---
name: Bug report
about: Something does not light up, looks wrong, or uses too much CPU
labels: bug
---

**What happened, and what did you expect?**

**Setup**
- BetterRGB version (`betterrgb-daemon --version`):
- OS:
- OpenRGB version:
- Devices (Devices view, or `betterrgb-cli devices`):

**Logs**
Quit BetterRGB from the tray, start it with `betterrgb-daemon --log-level debug --log-file betterrgb.log`,
reproduce the problem and attach `betterrgb.log`.

**High CPU?** Quit BetterRGB, run `betterrgb-daemon --profile-openrgb` and paste the table.
