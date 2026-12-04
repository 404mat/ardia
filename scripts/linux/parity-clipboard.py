import gi,json,sys
gi.require_version('Gtk','3.0')
from gi.repository import Gtk,Gdk
clipboard=Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
image=clipboard.wait_for_image()
if image is None:
    print('No native clipboard image',file=sys.stderr)
    sys.exit(1)
image.savev(sys.argv[1],'png',[],[])
print(json.dumps({'width':image.get_width(),'height':image.get_height(),'consumer':'independent GTK clipboard image reader'}))
