#!/usr/bin/env python3
"""Rebuild the Watchdog Octant brand system. Requires Python, fonttools, Pillow, Inkscape and a HarfBuzz shared library."""
from pathlib import Path
import ctypes as C, ctypes.util, math, subprocess, shutil, hashlib, json
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.boundsPen import BoundsPen
from fontTools.pens.transformPen import TransformPen
from PIL import Image

ROOT=Path(__file__).resolve().parent
FONT=ROOT/'Geist-Variable.ttf'
OUT=ROOT.parent/'kit' if ROOT.name=='source' and (ROOT.parent/'kit').exists() else ROOT.parent
SVG=OUT/'svg'; FAV=OUT/'favicon'; PNG=OUT/'png'; QA=ROOT.parent/'qa'
for p in (SVG,FAV,PNG,QA):p.mkdir(parents=True,exist_ok=True)
DARK='#EFEDE8'; LIGHT='#24231F'; BG_DARK='#191918'; BG_LIGHT='#E8E7E2'
THEMES={'dark':(DARK,BG_DARK),'light':(LIGHT,BG_LIGHT)}

# True font shaping through HarfBuzz; fonttools converts positioned glyphs to paths.
hb=C.CDLL(ctypes.util.find_library('harfbuzz') or 'libharfbuzz.so.0')
for sym,restype,argtypes in [('hb_blob_create_from_file',C.c_void_p,[C.c_char_p]),('hb_face_create',C.c_void_p,[C.c_void_p,C.c_uint]),('hb_font_create',C.c_void_p,[C.c_void_p]),('hb_ot_font_set_funcs',None,[C.c_void_p]),('hb_font_set_scale',None,[C.c_void_p,C.c_int,C.c_int]),('hb_buffer_create',C.c_void_p,[]),('hb_buffer_add_utf8',None,[C.c_void_p,C.c_char_p,C.c_int,C.c_uint,C.c_int]),('hb_buffer_guess_segment_properties',None,[C.c_void_p]),('hb_shape',None,[C.c_void_p,C.c_void_p,C.c_void_p,C.c_uint]),('hb_buffer_destroy',None,[C.c_void_p]),('hb_font_destroy',None,[C.c_void_p]),('hb_face_destroy',None,[C.c_void_p]),('hb_blob_destroy',None,[C.c_void_p])]:
 f=getattr(hb,sym); f.restype=restype;f.argtypes=argtypes
class Info(C.Structure):_fields_=[('codepoint',C.c_uint32),('mask',C.c_uint32),('cluster',C.c_uint32),('var1',C.c_uint32),('var2',C.c_uint32)]
class Pos(C.Structure):_fields_=[('x_advance',C.c_int32),('y_advance',C.c_int32),('x_offset',C.c_int32),('y_offset',C.c_int32),('var',C.c_uint32)]
hb.hb_buffer_get_glyph_infos.restype=C.POINTER(Info);hb.hb_buffer_get_glyph_infos.argtypes=[C.c_void_p,C.POINTER(C.c_uint)]
hb.hb_buffer_get_glyph_positions.restype=C.POINTER(Pos);hb.hb_buffer_get_glyph_positions.argtypes=[C.c_void_p,C.POINTER(C.c_uint)]
def instance(w):
 p=QA/f'Geist-{w}.ttf'; t=instantiateVariableFont(TTFont(FONT),{'wght':w},inplace=True);t.save(p);return t,p

def shape(s,w,tracking=0):
 f,p=instance(w);blob=hb.hb_blob_create_from_file(str(p).encode());face=hb.hb_face_create(blob,0);font=hb.hb_font_create(face);hb.hb_ot_font_set_funcs(font);upm=f['head'].unitsPerEm;hb.hb_font_set_scale(font,upm,upm);buf=hb.hb_buffer_create();raw=s.encode();hb.hb_buffer_add_utf8(buf,raw,len(raw),0,len(raw));hb.hb_buffer_guess_segment_properties(buf);hb.hb_shape(font,buf,None,0)
 n=C.c_uint();is_=hb.hb_buffer_get_glyph_infos(buf,C.byref(n));ps=hb.hb_buffer_get_glyph_positions(buf,C.byref(n));gs=f.getGlyphSet(); names=f.getGlyphOrder(); arr=[]; x=0;y=0
 bound=BoundsPen(gs)
 for i in range(n.value):
  g=names[is_[i].codepoint]; dx=x+ps[i].x_offset;dy=y+ps[i].y_offset; arr.append((g,dx,dy));gs[g].draw(TransformPen(bound,(1,0,0,1,dx,dy)));x+=ps[i].x_advance+tracking;y+=ps[i].y_advance
 for destructor,ptr in [(hb.hb_buffer_destroy,buf),(hb.hb_font_destroy,font),(hb.hb_face_destroy,face),(hb.hb_blob_destroy,blob)]:destructor(ptr)
 return gs,arr,bound.bounds

MAIN=shape('Watchdog',650,-8)
BY=shape('by NostrMash',400,0)

def fmt(v):return f'{v:.4f}'.rstrip('0').rstrip('.') if v else '0'
def outline(sh,target_h,x,y):
 gs,arr,b=sh; a,b0,c,d=b;scale=target_h/(d-b0);pen=SVGPathPen(gs,ntos=fmt)
 for g,dx,dy in arr:
  gs[g].draw(TransformPen(pen,(scale,0,0,-scale,x+scale*(dx-a),y+scale*(d-dy))))
 return pen.getCommands(),(c-a)*scale

# Master mark: 64-unit mathematical octagonal construction. 4 identical quadrants.
# On each ring diagonal thickness equals its orthogonal thickness.
def poly_rot(poly,turn,c=32):
 arr=[]
 for x,y in poly:
  for _ in range(turn):x,y=2*c-y,x
  arr.append((x,y))
 return arr

def polyd(poly):return 'M'+' L'.join(f'{fmt(x)} {fmt(y)}' for x,y in poly)+' Z'

def ring_quadrant(lo,chamfer,gap,thick,c=32):
 c0=lo+chamfer; g=c-gap/2; il=lo+thick; ic=c0+thick*(math.sqrt(2)-1)
 return [(g,lo),(c0,lo),(lo,c0),(lo,g),(il,g),(il,ic),(ic,il),(g,il)]

# 56x56 visible master, outer 7, inner 5, gap 6, 9.5-diameter center.
outer=ring_quadrant(4,17,6,7)
inner=ring_quadrant(17,8,6,5)
def mark_parts(color,scale=1,tx=0,ty=0,micro=False):
 # At 16 CSS pixels the inner ring becomes subpixel noise; the approved micro mark
 # deliberately retains the octagonal four-part outer band and the central sentinel.
 if micro:
  rings=(ring_quadrant(1,4,2,2,c=8),);cc=8;rr=1.5
 else:rings=(outer,inner);cc=32;rr=4.75
 d=' '.join(polyd(poly_rot(p,n,c=cc)) for p in rings for n in range(4))
 return f'<g fill="{color}" transform="translate({fmt(tx)} {fmt(ty)}) scale({fmt(scale)})"><path d="{d}"/><circle cx="{cc}" cy="{cc}" r="{rr}"/></g>'

def svg_doc(w,h,inner,title,desc=''):
 return f'<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {fmt(w)} {fmt(h)}" role="img" aria-labelledby="title desc">\n<title id="title">{title}</title><desc id="desc">{desc or title}</desc>\n{inner}\n</svg>\n'
def write(p,s):p.write_text(s,encoding='utf-8')

def wordmark(color,main_h=30,x=0,y=0):
 d,w=outline(MAIN,main_h,x,y);return f'<path fill="{color}" d="{d}"/>',w

def export_png(src,dest,width,height=None):
 args=['inkscape',str(src),f'--export-filename={dest}',f'--export-width={width}'];
 if height:args.append(f'--export-height={height}')
 subprocess.run(args,stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL,check=True)

# Lockups tailored for app shells: primary endorsed and compact unendorsed.
for theme,(ink,bg) in THEMES.items():
 write(SVG/f'watchdog-mark-{theme}.svg',svg_doc(64,64,mark_parts(ink),'Watchdog Octant mark','Monochrome octagonal sentinel with two concentric segmented rings and a central point.'))
 write(SVG/f'watchdog-mark-micro-{theme}.svg',svg_doc(16,16,mark_parts(ink,micro=True),'Watchdog Octant micro mark'))
 main,w=wordmark(ink,30,4,4);write(SVG/f'watchdog-wordmark-{theme}.svg',svg_doc(w+8,38,main,'Watchdog wordmark'))
 # 48px visible mark, 46px optical type stack, 12px gap.
 m=mark_parts(ink,48/56,8-(4*48/56),8-(4*48/56));main,w=wordmark(ink,30,68,9)
 by,bw=outline(BY,11.5,68,43.5);lockwidth=max(w,bw)+76
 write(SVG/f'watchdog-lockup-{theme}.svg',svg_doc(lockwidth,64,m+main+f'<path fill="{ink}" d="{by}"/>','Watchdog by NostrMash','Endorsed horizontal lockup with outlined Geist lettering.'))
 # Compact, no tiny endorsement; 32px visible mark, 24px type.
 comp=mark_parts(ink,32/56,6-4*32/56,6-4*32/56);main,w=wordmark(ink,24,47,10)
 write(SVG/f'watchdog-compact-{theme}.svg',svg_doc(w+53,44,comp+main,'Watchdog compact lockup'))
 for name in ['lockup','compact','wordmark','mark']:
  src=SVG/f'watchdog-{name}-{theme}.svg';export_png(src,PNG/f'watchdog-{name}-{theme}.png',1024 if name!='mark' else 512)
 # Fixed-theme favicon and icon tiles; micro design for 16 px, master for 24+ px.
 for size in [16,24,32,48,64,180,192,512]:
  micro=size==16;scale=(size/16 if micro else size*(0.88 if size==24 else 0.78)/56);tx=(size-16*scale)/2 if micro else (size-64*scale)/2
  # micro icon uses 1px at a 16px target, master has 6% inset at 24px, 11% at larger sizes.
  content=f'<rect width="{size}" height="{size}" rx="{fmt(size*0.14)}" fill="{bg}"/>'+mark_parts(ink,scale,tx,tx,micro=micro)
  s=svg_doc(size,size,content,'Watchdog Octant icon');temp=QA/f'icon-{theme}-{size}.svg';write(temp,s)
  export_png(temp,FAV/f'watchdog-icon-{theme}-{size}.png',size,size)
  if size==16:write(FAV/f'favicon-{theme}.svg',s)
 # ICO with actual distinct small-size rendering, not automatic rescale.
 imgs={s:Image.open(FAV/f'watchdog-icon-{theme}-{s}.png').convert('RGBA') for s in [16,24,32,48,64]}
 # Pillow ICO append_images selects explicit size if present.
 imgs[64].save(FAV/f'favicon-{theme}.ico',format='ICO',sizes=[(s,s) for s in imgs],append_images=[imgs[s] for s in [16,24,32,48]])
 for im in imgs.values():im.close()
 # Full-bleed maskable PWA icon, mark fits inside central safe circle (max radial < 0.36*canvas).
 size=512;scale=size*.58/56;tx=(size-64*scale)/2
 tmp=QA/f'maskable-{theme}.svg';write(tmp,svg_doc(size,size,f'<rect width="512" height="512" fill="{bg}"/>'+mark_parts(ink,scale,tx,tx),'Watchdog maskable app icon'))
 export_png(tmp,FAV/f'watchdog-maskable-{theme}-512.png',512,512)

# Adaptive SVG favicon, dark tile fallback for UA without media query support.
# 32-unit viewbox, micro mark for strong small-size rendering.
path=mark_parts('currentColor',2,0,0,micro=True)
content='<style>:root{color:#EFEDE8}.tile{fill:#191918}@media(prefers-color-scheme:light){:root{color:#24231F}.tile{fill:#E8E7E2}}</style><rect class="tile" width="32" height="32" rx="4.5"/>'+path
write(FAV/'favicon.svg',svg_doc(32,32,content,'Watchdog adaptive favicon'))
shutil.copyfile(FAV/'favicon-dark.ico',FAV/'favicon.ico')
shutil.copyfile(FAV/'watchdog-icon-dark-180.png',FAV/'apple-touch-icon.png')
shutil.copyfile(FAV/'watchdog-icon-dark-192.png',FAV/'icon-192.png')
shutil.copyfile(FAV/'watchdog-icon-dark-512.png',FAV/'icon-512.png')
shutil.copyfile(FAV/'watchdog-maskable-dark-512.png',FAV/'icon-maskable-512.png')
# Machine-readable geometry for future code/design tooling.
meta={'version':'1.0.0','font':'Geist Version 1.800','font_sha256':hashlib.sha256(FONT.read_bytes()).hexdigest(),'wordmark_weight':650,'wordmark_tracking_units':-8,'endorsement_weight':400,'master_viewbox':[0,0,64,64],'master_visible_bounds':[4,4,60,60],'micro_variant':'At 16px, omit the inner band; keep outer quadrants and center dot','outer_band':7,'inner_band':5,'ring_cut':6,'central_dot_diameter':9.5,'endorsed_lockup':{'visible_mark_height':48,'wordmark_height':30,'endorsement_height':11.5,'mark_wordmark_gap':12},'colors':{'dark_ink':DARK,'dark_background':BG_DARK,'light_ink':LIGHT,'light_background':BG_LIGHT}}
write(OUT/'source'/'geometry.json',json.dumps(meta,indent=2)+'\n')
print('Built',len(list(SVG.glob('*.svg'))),'SVGs,',len(list(FAV.iterdir())),'favicon/app assets')
print('Lockup width:',lockwidth,'x 64')
