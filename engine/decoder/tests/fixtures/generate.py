"""Rebuild deterministic synthetic PCM fixtures (no external recordings). Requires FFmpeg."""
from pathlib import Path
import os, subprocess, wave
here=Path(__file__).parent
os.chdir(here)
def signal(i, channel, bits):
    # Different periodic triangle calibration signals per channel; 24-bit cases
    # occupy all three bytes (a 16-bit intermediate cannot pass the comparison).
    period=199 if channel==0 else 137
    a=abs((i*2)% (2*period)-period)
    return (a*2-period)*((1<<(bits-1))-1)//(period*3)
def make(rate,bits):
    name=f'pcm{bits}-{rate}.wav'
    with wave.open(name,'wb') as out:
        out.setparams((2,bits//8,rate,0,'NONE','not compressed'))
        for i in range(rate//5):
            out.writeframesraw(b''.join(signal(i,c,bits).to_bytes(bits//8,'little',signed=True) for c in range(2)))
    return name
def ff(src,dst,*args):
    subprocess.run(['ffmpeg','-nostdin','-v','error','-y','-i',src,*args,dst],check=True)
if __name__=='__main__':
    for rate,bits in [(44100,16),(48000,24),(96000,24)]:
        src=make(rate,bits)
        ff(src,src.replace('.wav','.flac'),'-c:a','flac','-metadata','RePlAyGaIn_TrAcK_GaIn=-6.5 dB','-metadata','REPLAYGAIN_ALBUM_GAIN=+1.25 DB','-metadata','REPLAYGAIN_TRACK_PEAK=0.75','-metadata','REPLAYGAIN_ALBUM_PEAK=0.9')
    src='pcm16-44100.wav'
    ff(src,'cbr.mp3','-c:a','libmp3lame','-b:a','128k','-metadata','REPLAYGAIN_TRACK_GAIN=-3.0 dB')
    ff(src,'vbr.mp3','-c:a','libmp3lame','-q:a','3')
    ff(src,'vorbis.ogg','-c:a','libvorbis','-q:a','4')
    ff('pcm24-48000.wav','lossless.wv','-c:a','wavpack','-metadata','RePlAyGaIn_TrAcK_GaIn=-4.25 dB')
    # Split at a non-packet boundary so every sample at the track join matters.
    for title,trim in [('part-a.flac','end_sample=3713'),('part-b.flac','start_sample=3713')]:
        ff(src,title,'-af','atrim='+trim,'-c:a','flac')
