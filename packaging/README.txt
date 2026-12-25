Couchfin - a Jellyfin client for a controller and a sofa

WINDOWS
  Unpack the folder anywhere and run couchfin.exe.

LINUX (Bazzite, SteamOS, Fedora, Ubuntu)
  Unpack, then run ./install.sh. It copies the app to ~/.local/share/couchfin
  and adds it to the application list. Nothing needs root.
  For Steam Game Mode: in desktop mode open Steam, Games > Add a Non-Steam Game,
  tick Couchfin, Add. It then appears in Game Mode under Non-Steam.

CONTROLS
  A            choose, play/pause         Keyboard: Enter
  B            back                       Esc
  LB / RB      switch tab or season       Page Up / Page Down
  X            sort and filter, watched   X
  In the player:
    Left/Right   preview strip, A plays from there, B cancels
    LB / RB      10 seconds back / forward
    LT / RT      one minute back / forward
    X            skip intro, or next episode
    Y            audio and subtitles      Y
    Options (on screen) has speed, picture, quality, versions and chapters
    Menu         play/pause               Tab or Space
  F11 leaves or enters full screen. Ctrl+Q quits.
  If the controller switches off or disconnects, the film keeps playing.

MOUSE
  Point at anything to select it and click to open it. The wheel scrolls, and
  the arrows at the ends of a row turn it. The right button goes back.
  In the player, move the mouse for the buttons. Point at the time bar for a
  preview, click or drag it to go there. A double click on the film switches
  full screen. The pointer hides by itself.

SOUND
  Settings > Sound output picks the speakers and plays a test sound. The same
  list is in the player under Y. Details of the last film's sound are written to
  sound.txt in the settings folder.

SKIP INTRO
  Appears when the server marks intros (Jellyfin's Intro Skipper plugin does) or
  when the file has a chapter named Intro, Opening or similar.

  Settings > Intros and recaps can skip them without asking.

SLOW CONNECTION
  Settings > Streaming quality has the server convert anything larger. Original
  plays the file as it is and is best at home.

SUBTITLES
  Under Y: Fix timing shifts them while the film plays. Find online searches
  through the server, which needs a subtitle plugin such as Open Subtitles and an
  account that may manage subtitles.

OPTIONS
  couchfin --windowed --server http://192.168.1.20:8096
  --log writes the video engine's log to player.log in the settings folder, with
  sign-in details left out. It still names your server and what you played.

UPDATES
  Couchfin looks on GitHub for a new version at the start and once a day, and asks
  before it installs anything. Settings > Automatic updates turns this off;
  Check for updates looks right away. Only updates signed by the project are
  accepted. The version before stays in the folder "previous" until the next one.

Settings are in %APPDATA%\couchfin or ~/.config/couchfin.

LICENCE
  Couchfin is free software under the GNU General Public License, version 3, and
  comes without any warranty. See LICENSE.txt. Source code:
  https://github.com/IceLark8/couchfin
  The video engine is mpv (https://mpv.io) with FFmpeg, and the font is Inter.
  Their licences and those of all other parts are in the folder "licenses", which
  also says where the source code of each is.
