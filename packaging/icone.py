#!/usr/bin/env python3
"""Met l'icône de MéloDyx au gabarit des icônes macOS : dessin plein cadre
(packaging/icone-plein.png) découpé en carré arrondi de 824 px sur 1024, avec 100 px
de marge transparente, comme les applis d'Apple (et comme DomoTech).
Produit assets/icon-1024.png, icon-256.png et icon.icns. Demande Pillow."""
import os, shutil, subprocess, tempfile
from PIL import Image, ImageDraw

ici = os.path.dirname(os.path.abspath(__file__))
plein = Image.open(os.path.join(ici, "icone-plein.png")).convert("RGBA")

def dessine(taille):
    k = 4; n = taille * k
    marge, cote = round(n * 100 / 1024), round(n * 824 / 1024)
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    masque = Image.new("L", (cote, cote), 0)
    ImageDraw.Draw(masque).rounded_rectangle([0, 0, cote - 1, cote - 1], radius=round(cote * 0.225), fill=255)
    img.paste(plein.resize((cote, cote), Image.LANCZOS), (marge, marge), masque)
    return img.resize((taille, taille), Image.LANCZOS)

assets = os.path.join(ici, "..", "assets")
dessine(1024).save(os.path.join(assets, "icon-1024.png"))
dessine(256).save(os.path.join(assets, "icon-256.png"))
tmp = tempfile.mkdtemp(); jeu = os.path.join(tmp, "icon.iconset"); os.mkdir(jeu)
for s in (16, 32, 128, 256, 512):
    dessine(s).save(os.path.join(jeu, f"icon_{s}x{s}.png"))
    dessine(s * 2).save(os.path.join(jeu, f"icon_{s}x{s}@2x.png"))
subprocess.run(["iconutil", "-c", "icns", jeu, "-o", os.path.join(assets, "icon.icns")], check=True)
shutil.rmtree(tmp)
print("icônes écrites dans", os.path.normpath(assets))
