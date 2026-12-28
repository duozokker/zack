# Settings for dmgbuild, which writes the window layout itself and needs no Finder.
import os

app = os.environ["APP"]
assets = os.environ["ASSETS"]

format = "UDZO"
filesystem = "HFS+"
files = [app]
symlinks = {"Applications": "/Applications"}
icon = os.path.join(assets, "zack.icns")
# dmgbuild finds dmg@2x.png next to it and stores both sizes.
background = os.path.join(assets, "dmg.png")
window_rect = ((200, 200), (640, 400))
default_view = "icon-view"
show_toolbar = show_sidebar = show_status_bar = show_pathbar = show_tab_view = False
icon_size = 112
text_size = 13
icon_locations = {"Zack.app": (176, 210), "Applications": (464, 210)}
