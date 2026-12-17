"""Nautilus's menu for audio files, playlists and folders: Play in
Popamp, Add to Popamp playlist (#102). Needs nautilus-python."""

from gi.repository import Gio, GLib, GObject, Nautilus

MIME_TYPES = {"application/vnd.apple.mpegurl", "application/xspf+xml", "application/x-cue", "inode/directory"}

NAMES = {
    "C": ("Play in Popamp", "Add to Popamp playlist"),
    "ru": ("Играть в Popamp", "Добавить в плейлист Popamp"),
    "ko": ("Popamp에서 재생", "Popamp 재생 목록에 추가"),
    "zh_CN": ("在 Popamp 中播放", "添加到 Popamp 播放列表"),
    "cs": ("Přehrát v Popamp", "Přidat do playlistu Popamp"),
    "de": ("In Popamp abspielen", "Zur Popamp-Wiedergabeliste hinzufügen"),
    "el": ("Αναπαραγωγή στο Popamp", "Προσθήκη στη λίστα αναπαραγωγής του Popamp"),
    "es": ("Reproducir en Popamp", "Añadir a la lista de Popamp"),
    "fr": ("Lire dans Popamp", "Ajouter à la liste de lecture Popamp"),
    "it": ("Riproduci in Popamp", "Aggiungi alla playlist di Popamp"),
    "nl": ("Afspelen in Popamp", "Toevoegen aan Popamp-afspeellijst"),
    "pl": ("Odtwórz w Popamp", "Dodaj do playlisty Popamp"),
    "pt_BR": ("Reproduzir no Popamp", "Adicionar à playlist do Popamp"),
    "uk": ("Грати в Popamp", "Додати до плейлиста Popamp"),
}


def names():
    """The two items' names in the desktop's language."""
    for lang in GLib.get_language_names():
        if lang in NAMES:
            return NAMES[lang]
    return NAMES["C"]


def wanted(f):
    mime = f.get_mime_type()
    return f.is_directory() or mime.startswith("audio/") or mime in MIME_TYPES


class PopampMenu(GObject.GObject, Nautilus.MenuProvider):
    def get_file_items(self, *args):
        # Nautilus 43 on passes the files; older ones a window first.
        files = args[-1]
        paths = [f.get_location().get_path() for f in files]
        if not files or None in paths or not all(wanted(f) for f in files):
            return []
        play, add = names()
        return [self.item("PopampPlay", play, [], paths), self.item("PopampAdd", add, ["/ADD"], paths)]

    @staticmethod
    def item(name, label, flags, paths):
        item = Nautilus.MenuItem(name=f"PopampMenu::{name}", label=label, icon="popamp")
        item.connect("activate", lambda _: Gio.Subprocess.new(["popamp", *flags, *paths], Gio.SubprocessFlags.NONE))
        return item
