// Plays a game in a libretro core and writes what `film` of our emulators does:
// for each frame a small picture (32x28, RGB) and how loud it is.
// player CORE GAME OUT FRAMES PLAN [FRAME,...]
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <stdbool.h>
#include <stdarg.h>
#include <math.h>
#include <dlfcn.h>
#include "libretro.h"
static enum retro_pixel_format fmt = RETRO_PIXEL_FORMAT_0RGB1555;
static uint8_t *pic; static unsigned pw, ph; static double power; static long heard; static unsigned held;
static FILE *wav;
#define X(v) ((v)<<3|(v)>>2)
static void log_(enum retro_log_level l, const char *f, ...) { (void)l; (void)f; }
static bool env(unsigned cmd, void *data) {
  switch (cmd) {
    case RETRO_ENVIRONMENT_SET_PIXEL_FORMAT: fmt = *(enum retro_pixel_format*)data; return true;
    case RETRO_ENVIRONMENT_GET_SYSTEM_DIRECTORY: case RETRO_ENVIRONMENT_GET_SAVE_DIRECTORY: *(const char**)data = getenv("REFDIR"); return true;
    case RETRO_ENVIRONMENT_GET_LOG_INTERFACE: ((struct retro_log_callback*)data)->log = log_; return true;
    case RETRO_ENVIRONMENT_GET_VARIABLE: { struct retro_variable *q = data; q->value = NULL; if (!strcmp(q->key,"mesen_audio_sample_rate")) q->value = "48000"; if (!strcmp(q->key,"mesen_palette")) q->value = "Custom"; return q->value != NULL; }
    case RETRO_ENVIRONMENT_GET_CAN_DUPE: *(bool*)data = true; return true;
    default: return false;
  }
}
static void video(const void *d, unsigned w, unsigned h, size_t pitch) {
  if (!d) return;
  if (w != pw || h != ph) { pic = realloc(pic, w*h*3); pw = w; ph = h; }
  for (unsigned y = 0; y < h; y++) for (unsigned x = 0; x < w; x++) {
    const uint8_t *r = (const uint8_t*)d + y*pitch; uint8_t *o = pic + (y*w+x)*3;
    if (fmt == RETRO_PIXEL_FORMAT_XRGB8888) { uint32_t v = ((uint32_t*)r)[x]; o[0]=v>>16; o[1]=v>>8; o[2]=v; }
    else if (fmt == RETRO_PIXEL_FORMAT_RGB565) { uint16_t v = ((uint16_t*)r)[x]; o[0]=X(v>>11); o[1]=X(v>>6&31); o[2]=X(v&31); }
    else { uint16_t v = ((uint16_t*)r)[x]; o[0]=X(v>>10&31); o[1]=X(v>>5&31); o[2]=X(v&31); }
  }
}
static void one(int16_t l, int16_t r) { power += (double)l*l/1073741824.0; heard++; if (wav) { int16_t s[2]={l,r}; fwrite(s,2,2,wav);} }
static size_t many(const int16_t *d, size_t n) { for (size_t i = 0; i < n; i++) one(d[2*i], d[2*i+1]); return n; }
static void poll(void) {}
static int16_t input(unsigned port, unsigned dev, unsigned idx, unsigned id) {
  if (port || idx) return 0; if ((dev & 0xff) != RETRO_DEVICE_JOYPAD) return 0;
  if (id == RETRO_DEVICE_ID_JOYPAD_MASK) return held; return id < 16 ? held >> id & 1 : 0;
}
struct step { unsigned from, to, bits; } plan[100000]; static int steps;
int main(int c, char **v) {
  if (c < 6) return 2;
  void *so = dlopen(v[1], RTLD_NOW); if (!so) { puts(dlerror()); return 3; }
#define F(n) __typeof__(n) *n##_ = dlsym(so, #n)
  F(retro_set_environment); F(retro_set_video_refresh); F(retro_set_audio_sample); F(retro_set_audio_sample_batch); F(retro_set_input_poll); F(retro_set_input_state); F(retro_init); F(retro_load_game); F(retro_run); F(retro_get_system_av_info); F(retro_set_controller_port_device);
  retro_set_environment_(env); retro_init_(); retro_set_video_refresh_(video); retro_set_audio_sample_(one); retro_set_input_poll_(poll); retro_set_input_state_(input);
  retro_set_audio_sample_batch_(many);
  FILE *f = fopen(v[2], "rb"); if (!f) return 4; fseek(f,0,2); long n = ftell(f); rewind(f); void *rom = malloc(n); if (fread(rom,1,n,f)!=(size_t)n) return 4; fclose(f);
  struct retro_game_info g = { v[2], rom, n, NULL };
  if (!retro_load_game_(&g)) { puts("the core refuses it"); return 5; }
  retro_set_controller_port_device_(0, RETRO_DEVICE_JOYPAD);
  struct retro_system_av_info av; retro_get_system_av_info_(&av);
  unsigned frames = atoi(v[4]); 
  FILE *p = fopen(v[5], "r"); if (!p) return 6; while (fscanf(p, "%u %u %u", &plan[steps].from, &plan[steps].to, &plan[steps].bits) == 3) steps++; fclose(p);
  char name[4096]; snprintf(name, sizeof name, "%s.thumbs", v[3]); FILE *t = fopen(name, "wb"); snprintf(name, sizeof name, "%s.loud", v[3]); FILE *a = fopen(name, "wb");
  if (getenv("WAV")) { snprintf(name, sizeof name, "%s.pcm", v[3]); wav = fopen(name, "wb"); fprintf(stderr, "%f\n", av.timing.sample_rate); }
  for (unsigned i = 1; i <= frames; i++) {
    held = 0; for (int s = 0; s < steps; s++) if (i >= plan[s].from && i < plan[s].to) held |= plan[s].bits;
    power = 0; heard = 0; retro_run_();
    uint8_t small[32*28*3] = {0}; unsigned hh = ph;
    if (pic) for (int y = 0; y < 28; y++) for (int x = 0; x < 32; x++) { unsigned x0=x*pw/32,x1=(x+1)*pw/32,y0=y*hh/28,y1=(y+1)*hh/28; unsigned long s[3]={0},k=0;
      for (unsigned yy=y0; yy<y1; yy++) for (unsigned xx=x0; xx<x1; xx++) { uint8_t *q=pic+(yy*pw+xx)*3; s[0]+=q[0]; s[1]+=q[1]; s[2]+=q[2]; k++; }
      for (int j=0;j<3;j++) small[(y*32+x)*3+j]=k?s[j]/k:0; }
    fwrite(small,1,sizeof small,t); float loud = heard ? sqrt(power/heard) : 0; fwrite(&loud,4,1,a);
    if (c > 6) { char want[32]; snprintf(want,sizeof want,",%u,",i); char all[4096]; snprintf(all,sizeof all,",%s,",v[6]); if (strstr(all,want) && pic) { snprintf(name,sizeof name,"%s-%u.ppm",v[3],i); FILE *o=fopen(name,"wb"); fprintf(o,"P6 %u %u 255\n",pw,ph); fwrite(pic,3,pw*ph,o); fclose(o);} }
  }
  fclose(t); fclose(a); if (wav) fclose(wav); return 0;
}
