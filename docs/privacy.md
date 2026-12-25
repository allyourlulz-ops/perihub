# Privacy policy

Last updated: 17 December 2026

PeriHub is a free, non-commercial, open-source project maintained by a private individual,
[hex-dump](https://github.com/hex-dump), based in Italy. It is not a company and does not sell
anything. Contact: <perihub.app@outlook.com>.

This policy covers the PeriHub app. It is written to meet the EU General Data Protection Regulation
(GDPR, Regulation (EU) 2016/679) and the Italian Personal Data Protection Code (Legislative Decree
196/2003, as amended by Legislative Decree 101/2018).

## Data that stays on your PC

PeriHub keeps your settings, saved lightings, app profiles, macros, the backups it makes before
writing to a device, and a log file (under 1 MB, which records devices connecting, errors and
updates, never your key presses or the apps you use) on your PC only. Review any report or
attached diagnostic files before sharing them. You can delete it at any time by removing these
folders:

- Linux: `~/.config/perihub/`, `~/.local/state/perihub/` and `~/.local/share/io.github.hexdump.perihub/`
- Windows: `%APPDATA%\perihub\` and `%LOCALAPPDATA%\io.github.hexdump.perihub\`
- Windows (Microsoft Store): under `%LOCALAPPDATA%\Packages\perihub.PeriHub_h0aecagh2z5dy\LocalCache\`
  (shown in **Settings**)

## Key presses and apps in focus

Reactive lighting and software macros read key presses, and app profiles read which app is in
focus (its executable name or window class, never window titles or contents). This happens only on
your PC, only while you use those features, and nothing of it is stored, logged or sent. The
[Safety](https://github.com/hex-dump/perihub#safety) section of the README explains exactly what is
read and when.

## Update checks on Windows and Linux

On Windows, when PeriHub starts and then once a day, it asks GitHub for a small file describing the
latest release. The request for `latest.json` tells GitHub your IP address, PeriHub version,
operating system and CPU architecture. No identifier, setting or device information is sent, and
the maintainer receives nothing. You can turn it off in **Settings → Updates**. When it finds a new
version it downloads it from GitHub right away, so that the update starts at once, but it installs
it only when you click **Update and restart**. On Linux the `.deb`, `.rpm`, AppImage and Flatpak
make the same request, which only shows a notice with a link to the release page: they install
nothing by themselves. The Arch package from the AUR, and Windows when PeriHub was installed from
the Microsoft Store or with Scoop, skip these checks, as those are updated by their package
manager.

## Things that happen only when you ask

- **Reports and requests.** Review the device details and readings before sending them. You can use
  a form in your browser or sign in to send an issue from PeriHub. GitHub issues are public and
  include your GitHub username.
- **GitHub sign-in.** PeriHub keeps the access token in the system keyring, or in memory until you
  quit if the keyring is unavailable. Use **Settings → Problems & logs → Sign out of GitHub** to
  remove it locally. To revoke access, use
  [Authorized GitHub Apps](https://github.com/settings/applications).
- **USB recordings.** If you start a recording for a device request, review what you captured
  before sharing the file. Avoid typing private information during recording.
- **Macros that open a website** start your browser, which connects on its own.

## Donations

Donations go through **Buy Me a Coffee**, which handles payments with its own partners under
[its privacy policy](https://www.buymeacoffee.com/privacy-policy). The maintainer receives only
what Buy Me a Coffee passes on to creators, such as the name and message you choose to leave, and
uses it only to see and thank supporters. It is not shared with anyone. Donations are optional and
unlock nothing.

## Your rights

Under the GDPR you have the right to access, correct and delete your personal data, to restrict or
object to its processing, and to data portability. Since the maintainer collects no personal data
through the app, there is normally nothing to access or delete. For data held by GitHub or Buy Me
a Coffee, they are the ones who can act on your request, and their policies explain how.

You also have the right to lodge a complaint with a supervisory authority: in Italy, the
[Garante per la protezione dei dati personali](https://www.garanteprivacy.it/), or the authority
of the EU country where you live or work.

## Children

PeriHub is not aimed at children and, since it collects no personal data, collects none from
children either.

## Changes to this policy

If PeriHub changes how it handles data, this page will be updated first, with a new date at the
top. Every change is visible in the
[history of this file](https://github.com/hex-dump/perihub/commits/main/docs/privacy.md).

## Contact

For questions about this policy or your data, write to <perihub.app@outlook.com>. You can also
open a discussion on [GitHub Discussions](https://github.com/hex-dump/perihub/discussions), which
is public. Security issues go through GitHub's
[private report](https://github.com/hex-dump/perihub/security/advisories/new) form, as explained in
[SECURITY.md](https://github.com/hex-dump/perihub/blob/main/SECURITY.md).
