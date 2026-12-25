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
  X            sort, watched on/off       X
  In the player:
    Left/Right   preview strip, A plays from there, B cancels
    LB / RB      10 seconds back / forward
    LT / RT      one minute back / forward
    X            skip intro, or next episode
    Y            audio and subtitles      Y
    Menu         play/pause               Tab or Space
  F11 leaves or enters full screen. Ctrl+Q quits.

SOUND
  Settings > Sound output picks the speakers and plays a test sound. The same
  list is in the player under Y. Details of the last film's sound are written to
  sound.txt in the settings folder.

SKIP INTRO
  Appears when the server marks intros (Jellyfin's Intro Skipper plugin does) or
  when the file has a chapter named Intro, Opening or similar.

OPTIONS
  couchfin --windowed --server http://192.168.1.20:8096
  --log writes the video engine's full log to player.log in the settings folder.
  It contains your sign-in token, so don't share it.

Settings are in %APPDATA%\couchfin or ~/.config/couchfin.
The video engine is mpv (https://mpv.io), GPL v2 or later. The font is Inter (OFL).
