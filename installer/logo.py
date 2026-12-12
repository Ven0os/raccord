from PIL import Image, ImageDraw, ImageFilter
S=1024; K=4; N=S*K
def P(pts): return [(x*N,y*N) for x,y in pts]
img=Image.new('RGBA',(N,N),(0,0,0,0))
# Night-blue rounded square with vertical gradient.
grad=Image.new('RGBA',(N,N))
gd=ImageDraw.Draw(grad)
for y in range(0,N,4):
    t=y/N
    c=(int(22-10*t),int(52-22*t),int(110-46*t),255)
    gd.rectangle([0,y,N,y+4],fill=c)
mask=Image.new('L',(N,N),0)
m=0.045*N; r=0.22*N
ImageDraw.Draw(mask).rounded_rectangle([m,m,N-m,N-m],radius=r,fill=255)
img.paste(grad,(0,0),mask)
d=ImageDraw.Draw(img)
# Soft top highlight and thin cyan rim.
rim=Image.new('RGBA',(N,N),(0,0,0,0))
ImageDraw.Draw(rim).rounded_rectangle([m,m,N-m,N-m],radius=r,outline=(120,225,255,90),width=int(0.008*N))
img=Image.alpha_composite(img,rim)
# Glow behind the marks.
glow=Image.new('RGBA',(N,N),(0,0,0,0))
gdr=ImageDraw.Draw(glow)
cyan=P([(0.27,0.25),(0.47,0.355),(0.47,0.645),(0.27,0.75)])
play=P([(0.53,0.355),(0.78,0.5),(0.53,0.645)])
gdr.polygon(cyan,fill=(90,235,255,150)); gdr.polygon(play,fill=(200,245,255,110))
glow=glow.filter(ImageFilter.GaussianBlur(0.035*N))
glow.putalpha(Image.fromarray(__import__('numpy').minimum(__import__('numpy').array(glow.getchannel('A')),__import__('numpy').array(mask))))
img=Image.alpha_composite(img,glow)
d=ImageDraw.Draw(img)
d.polygon(cyan,fill=(92,236,255,255))
d.polygon(play,fill=(255,255,255,255))
img=img.resize((S,S),Image.LANCZOS)
img.save('raccord-1024.png')
for s in (16,24,32,48,64,128,256,512):
    img.resize((s,s),Image.LANCZOS).save(f'raccord-{s}.png')
