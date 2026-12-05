// SPDX-License-Identifier: GPL-3.0-or-later
// Original guest acceptance program for the XAudio2 voice filters, the send
// filters and the two built-in effects. Freestanding: no CRT and no SDK
// headers. Layouts, constants and ranges are written here from the public
// Microsoft Learn XAudio2 reference.
//
// The process exit code is the line of the first failed check, or 0.
//
// Offline unscheduled contract (docs/runtime/xaudio2.md): a valid
// IXAudio2SourceVoice::GetState call renders one 480-frame quantum at 48 kHz
// when a source voice is playing, or when silence would still change a level
// or an effect tail. The program renders exactly sixteen quanta, which the
// runner compares.
//
// Filtered levels follow from the documented state variable recurrence. For
// Frequency = 2 sin(pi * 1000 / 48000), OneOverQ = 1 and a 12 kHz sine
// (z = j), the low-pass magnitude is F*F / |D| and the high-pass magnitude
// is 2 / |D|, where |D| = |F + j(2 - F*F - F)| = 1.856697. With an input
// amplitude of 0.5 the RMS levels are 0.0032581 and 0.380841.

typedef unsigned char u8;
typedef unsigned short u16;
typedef unsigned int u32;
typedef unsigned long long u64;
typedef int HRESULT;
typedef u32 ULONG;

#define API __declspec(dllimport)
API void __stdcall ExitProcess(u32 code);

typedef struct { u32 a; u16 b, c; u8 d[8]; } GUID;

#pragma pack(push, 2)
typedef struct { u16 tag, channels; u32 rate, avg; u16 align, bits, cb; } WAVEFORMATEX;
#pragma pack(pop)

#pragma pack(push, 1)
typedef struct {
    u32 Flags, AudioBytes; const u8 *pAudioData;
    u32 PlayBegin, PlayLength, LoopBegin, LoopLength, LoopCount; void *pContext;
} XAUDIO2_BUFFER;
typedef struct { void *pCurrentBufferContext; u32 BuffersQueued; u64 SamplesPlayed; } XAUDIO2_VOICE_STATE;
typedef struct { u32 CreationFlags, ActiveFlags, InputChannels, InputSampleRate; } XAUDIO2_VOICE_DETAILS;
typedef struct { u32 Type; float Frequency, OneOverQ; } XAUDIO2_FILTER_PARAMETERS;
typedef struct { void *pEffect; int InitialState; u32 OutputChannels; } XAUDIO2_EFFECT_DESCRIPTOR;
typedef struct { u32 EffectCount; const XAUDIO2_EFFECT_DESCRIPTOR *pEffectDescriptors; } XAUDIO2_EFFECT_CHAIN;
typedef struct { float *pPeakLevels, *pRMSLevels; u32 ChannelCount; } VOLUMEMETER_LEVELS;
typedef struct {
    float WetDryMix;
    u32 ReflectionsDelay;
    u8 ReverbDelay, RearDelay, SideDelay, PositionLeft, PositionRight,
        PositionMatrixLeft, PositionMatrixRight, EarlyDiffusion, LateDiffusion,
        LowEQGain, LowEQCutoff, HighEQGain, HighEQCutoff;
    float RoomFilterFreq, RoomFilterMain, RoomFilterHF, ReflectionsGain, ReverbGain,
        DecayTime, Density, RoomSize;
    int DisableLateField;
} REVERB_PARAMETERS;
typedef struct { u32 Flags; void *pOutputVoice; } XAUDIO2_SEND_DESCRIPTOR;
typedef struct { u32 SendCount; const XAUDIO2_SEND_DESCRIPTOR *pSends; } XAUDIO2_VOICE_SENDS;
#pragma pack(pop)
_Static_assert(sizeof(XAUDIO2_FILTER_PARAMETERS) == 12, "packed filter parameters");
_Static_assert(sizeof(XAUDIO2_EFFECT_DESCRIPTOR) == 16, "packed effect descriptor");
_Static_assert(sizeof(XAUDIO2_EFFECT_CHAIN) == 12, "packed effect chain");
_Static_assert(sizeof(VOLUMEMETER_LEVELS) == 20, "packed meter levels");
_Static_assert(sizeof(REVERB_PARAMETERS) == 57, "packed reverb parameters");
_Static_assert(sizeof(XAUDIO2_SEND_DESCRIPTOR) == 12, "packed send descriptor");

typedef struct IUnknown IUnknown;
typedef struct {
    HRESULT (*QueryInterface)(IUnknown *, const GUID *, IUnknown **);
    ULONG (*AddRef)(IUnknown *);
    ULONG (*Release)(IUnknown *);
} IUnknownVtbl;
struct IUnknown { const IUnknownVtbl *v; };

#define VOICE_METHODS                                                          \
    void (*GetVoiceDetails)(void *, XAUDIO2_VOICE_DETAILS *);                  \
    HRESULT (*SetOutputVoices)(void *, const XAUDIO2_VOICE_SENDS *);           \
    HRESULT (*SetEffectChain)(void *, const XAUDIO2_EFFECT_CHAIN *);           \
    HRESULT (*EnableEffect)(void *, u32, u32);                                 \
    HRESULT (*DisableEffect)(void *, u32, u32);                                \
    void (*GetEffectState)(void *, u32, int *);                                \
    HRESULT (*SetEffectParameters)(void *, u32, const void *, u32, u32);       \
    HRESULT (*GetEffectParameters)(void *, u32, void *, u32);                  \
    HRESULT (*SetFilterParameters)(void *, const XAUDIO2_FILTER_PARAMETERS *, u32); \
    void (*GetFilterParameters)(void *, XAUDIO2_FILTER_PARAMETERS *);          \
    HRESULT (*SetOutputFilterParameters)(void *, void *, const XAUDIO2_FILTER_PARAMETERS *, u32); \
    void (*GetOutputFilterParameters)(void *, void *, XAUDIO2_FILTER_PARAMETERS *); \
    HRESULT (*SetVolume)(void *, float, u32);                                  \
    void (*GetVolume)(void *, float *);                                        \
    HRESULT (*SetChannelVolumes)(void *, u32, const float *, u32);             \
    void (*GetChannelVolumes)(void *, u32, float *);                           \
    HRESULT (*SetOutputMatrix)(void *, void *, u32, u32, const float *, u32);  \
    void (*GetOutputMatrix)(void *, void *, u32, u32, float *);                \
    void (*DestroyVoice)(void *);

typedef struct { VOICE_METHODS } VoiceVtbl;
typedef struct { const VoiceVtbl *v; } Voice;
typedef struct {
    VOICE_METHODS
    HRESULT (*Start)(void *, u32, u32);
    HRESULT (*Stop)(void *, u32, u32);
    HRESULT (*SubmitSourceBuffer)(void *, const XAUDIO2_BUFFER *, const void *);
    HRESULT (*FlushSourceBuffers)(void *);
    HRESULT (*Discontinuity)(void *);
    HRESULT (*ExitLoop)(void *, u32);
    void (*GetState)(void *, XAUDIO2_VOICE_STATE *, u32);
    HRESULT (*SetFrequencyRatio)(void *, float, u32);
    void (*GetFrequencyRatio)(void *, float *);
    HRESULT (*SetSourceSampleRate)(void *, u32);
} SourceVtbl;
typedef struct { const SourceVtbl *v; } Source;
_Static_assert(sizeof(VoiceVtbl) == 19 * 8, "a voice has 19 methods");
_Static_assert(sizeof(SourceVtbl) == 29 * 8, "a source voice has 29 methods");

typedef struct IXAudio2 IXAudio2;
typedef struct {
    HRESULT (*QueryInterface)(IXAudio2 *, const GUID *, void **);
    ULONG (*AddRef)(IXAudio2 *);
    ULONG (*Release)(IXAudio2 *);
    HRESULT (*RegisterForCallbacks)(IXAudio2 *, void *);
    void (*UnregisterForCallbacks)(IXAudio2 *, void *);
    HRESULT (*CreateSourceVoice)(IXAudio2 *, Source **, const WAVEFORMATEX *, u32, float, void *,
                                 const XAUDIO2_VOICE_SENDS *, const XAUDIO2_EFFECT_CHAIN *);
    HRESULT (*CreateSubmixVoice)(IXAudio2 *, Voice **, u32, u32, u32, u32,
                                 const XAUDIO2_VOICE_SENDS *, const XAUDIO2_EFFECT_CHAIN *);
    HRESULT (*CreateMasteringVoice)(IXAudio2 *, Voice **, u32, u32, u32, const void *,
                                    const XAUDIO2_EFFECT_CHAIN *, u32);
    HRESULT (*StartEngine)(IXAudio2 *);
    void (*StopEngine)(IXAudio2 *);
    HRESULT (*CommitChanges)(IXAudio2 *, u32);
    void (*GetPerformanceData)(IXAudio2 *, void *);
    void (*SetDebugConfiguration)(IXAudio2 *, void *, void *);
} IXAudio2Vtbl;
struct IXAudio2 { const IXAudio2Vtbl *v; };

API HRESULT __stdcall XAudio2Create(IXAudio2 **, u32, u32);
API HRESULT __stdcall CreateAudioVolumeMeter(IUnknown **);
API HRESULT __stdcall CreateAudioReverb(IUnknown **);

#define S_OK ((HRESULT)0)
#define E_NOTIMPL ((HRESULT)0x80004001)
#define E_NOINTERFACE ((HRESULT)0x80004002)
#define E_POINTER ((HRESULT)0x80004003)
#define E_INVALIDARG ((HRESULT)0x80070057)
#define INVALID_CALL ((HRESULT)0x88960001)
#define END_OF_STREAM 0x40u
#define PLAY_TAILS 0x20u
#define USE_FILTER 0x8u
#define SEND_USE_FILTER 0x80u
#define LOOP_INFINITE 255u
#define LOW_PASS 0u
#define HIGH_PASS 2u
#define F1000 0.13080626f

static const GUID IID_IUnknown_ = {0, 0, 0, {0xC0, 0, 0, 0, 0, 0, 0, 0x46}};
static const GUID IID_Other = {0x12345678, 0x9ABC, 0xDEF0, {1, 2, 3, 4, 5, 6, 7, 8}};

#define expect(ok) do { if (!(ok)) ExitProcess(__LINE__); } while (0)
#define within(value, low, high) ((value) >= (low) && (value) <= (high))
#define VOICE(source) ((Voice *)(source))
#define LOW_PASS_RMS(value) within((value), 0.003255f, 0.003261f)

// A 12 kHz sine of amplitude 0.5 and a 1 kHz square wave, 10 ms each.
static float tone[480];
static float burst[480];
static float peak[2], rms[2];
static REVERB_PARAMETERS reverb_in, reverb_out;
static void *foreign_vtable[3];
static struct { void **v; } foreign = {foreign_vtable};

static void render(Source *source) {
    XAUDIO2_VOICE_STATE state;
    source->v->GetState(source, &state, 0);
}

static HRESULT levels(void *voice, u32 index, u32 channels) {
    VOLUMEMETER_LEVELS request = {peak, rms, channels};
    peak[0] = peak[1] = rms[0] = rms[1] = -1.0f;
    return VOICE(voice)->v->GetEffectParameters(voice, index, &request, sizeof request);
}

static void reverb_defaults(REVERB_PARAMETERS *p) {
    p->WetDryMix = 100.0f;
    p->ReflectionsDelay = 5;
    p->ReverbDelay = 5;
    p->RearDelay = 5;
    p->SideDelay = 5;
    p->PositionLeft = 6;
    p->PositionRight = 6;
    p->PositionMatrixLeft = 27;
    p->PositionMatrixRight = 27;
    p->EarlyDiffusion = 8;
    p->LateDiffusion = 8;
    p->LowEQGain = 8;
    p->LowEQCutoff = 4;
    p->HighEQGain = 8;
    p->HighEQCutoff = 4;
    p->RoomFilterFreq = 5000.0f;
    p->RoomFilterMain = 0.0f;
    p->RoomFilterHF = 0.0f;
    p->ReflectionsGain = 0.0f;
    p->ReverbGain = 0.0f;
    p->DecayTime = 1.0f;
    p->Density = 100.0f;
    p->RoomSize = 100.0f;
    p->DisableLateField = 0;
}

static void check_effect_objects(IUnknown *effect) {
    IUnknown *same = 0;
    expect(effect->v->AddRef(effect) == 2);
    expect(effect->v->Release(effect) == 1);
    expect(effect->v->QueryInterface(effect, &IID_IUnknown_, &same) == S_OK && same == effect);
    expect(effect->v->Release(effect) == 1);
    expect(effect->v->QueryInterface(effect, &IID_Other, &same) == E_NOINTERFACE && !same);
    expect(effect->v->QueryInterface(effect, &IID_IUnknown_, 0) == E_POINTER);
}

static void check_chain_refusals(Source *s, IUnknown *meter, IUnknown *reverb) {
    XAUDIO2_EFFECT_DESCRIPTOR d = {meter, 1, 2};
    XAUDIO2_EFFECT_CHAIN chain = {1, &d};
    // The meter cannot change the channel count, and no reverb is 1 -> 2.
    expect(s->v->SetEffectChain(s, &chain) == E_INVALIDARG);
    d.pEffect = reverb;
    expect(s->v->SetEffectChain(s, &chain) == E_INVALIDARG);
    d.OutputChannels = 1;
    d.pEffect = 0;
    expect(s->v->SetEffectChain(s, &chain) == E_INVALIDARG);
    d.pEffect = &foreign;
    expect(s->v->SetEffectChain(s, &chain) == E_NOTIMPL);
    d.pEffect = (void *)0x10;
    expect(s->v->SetEffectChain(s, &chain) == E_POINTER);
    d.pEffect = meter;
    chain.EffectCount = 0;
    expect(s->v->SetEffectChain(s, &chain) == E_INVALIDARG);
    chain.EffectCount = 17;
    expect(s->v->SetEffectChain(s, &chain) == E_INVALIDARG);
    chain.EffectCount = 1;
    chain.pEffectDescriptors = 0;
    expect(s->v->SetEffectChain(s, &chain) == E_POINTER);
    expect(s->v->SetEffectChain(s, (const XAUDIO2_EFFECT_CHAIN *)0x10) == E_POINTER);
    // There is no chain yet.
    expect(s->v->EnableEffect(s, 0, 0) == INVALID_CALL);
}

static void check_filter_refusals(Source *s) {
    XAUDIO2_FILTER_PARAMETERS f = {0, 0.0f, 0.0f};
    s->v->GetFilterParameters(s, &f);
    expect(f.Type == LOW_PASS && f.Frequency == 1.0f && f.OneOverQ == 1.0f);
    f.Frequency = __builtin_nanf("");
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    f.Frequency = 1.5f;
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    f.Frequency = -0.5f;
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    f.Frequency = 0.5f;
    f.OneOverQ = 0.0f;
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    f.OneOverQ = 1.6f;
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    f.OneOverQ = __builtin_inff();
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    f.OneOverQ = 1.0f;
    f.Type = 6;
    expect(s->v->SetFilterParameters(s, &f, 0) == E_INVALIDARG);
    expect(s->v->SetFilterParameters(s, 0, 0) == E_POINTER);
    expect(s->v->SetFilterParameters(s, (const XAUDIO2_FILTER_PARAMETERS *)0x10, 0) == E_POINTER);
    s->v->GetFilterParameters(s, &f);
    expect(f.Frequency == 1.0f && f.OneOverQ == 1.0f);
}

static void check_meter_requests(Source *s) {
    VOLUMEMETER_LEVELS request = {peak, rms, 1};
    expect(s->v->GetEffectParameters(s, 0, &request, 19) == E_INVALIDARG);
    expect(s->v->GetEffectParameters(s, 1, &request, 20) == INVALID_CALL);
    expect(s->v->GetEffectParameters(s, 0, 0, 20) == E_POINTER);
    request.ChannelCount = 2;
    expect(s->v->GetEffectParameters(s, 0, &request, 20) == E_INVALIDARG);
    request.ChannelCount = 1;
    request.pPeakLevels = (float *)0x10;
    rms[0] = -1.0f;
    expect(s->v->GetEffectParameters(s, 0, &request, 20) == E_POINTER && rms[0] == -1.0f);
    request.pPeakLevels = 0;
    expect(s->v->GetEffectParameters(s, 0, &request, 20) == S_OK && rms[0] > 0.0f);
    request.pRMSLevels = 0;
    expect(s->v->GetEffectParameters(s, 0, &request, 20) == E_INVALIDARG);
    expect(s->v->SetEffectParameters(s, 0, &request, 20, 0) == E_NOTIMPL);
}

void entry(void) {
    for (int n = 0; n < 480; ++n) {
        tone[n] = (n & 3) == 1 ? 0.5f : (n & 3) == 3 ? -0.5f : 0.0f;
        burst[n] = ((n / 24) & 1) ? -0.5f : 0.5f;
    }
    WAVEFORMATEX mono = {3, 1, 48000, 48000 * 4, 4, 32, 0};
    XAUDIO2_BUFFER looping = {0, sizeof tone, (const u8 *)tone, 0, 0, 0, 0, LOOP_INFINITE, 0};
    XAUDIO2_BUFFER once = {END_OF_STREAM, sizeof burst, (const u8 *)burst, 0, 0, 0, 0, 0, 0};

    IUnknown *meter = 0, *master_meter = 0, *tail_meter = 0, *reverb = 0, *wide = 0;
    expect(CreateAudioVolumeMeter(0) == E_POINTER);
    expect(CreateAudioReverb((IUnknown **)0x10) == E_POINTER);
    expect(CreateAudioVolumeMeter(&meter) == S_OK && meter);
    expect(CreateAudioVolumeMeter(&master_meter) == S_OK && master_meter);
    expect(CreateAudioVolumeMeter(&tail_meter) == S_OK && tail_meter);
    expect(CreateAudioReverb(&reverb) == S_OK && reverb);
    expect(CreateAudioReverb(&wide) == S_OK && wide);
    check_effect_objects(meter);
    check_effect_objects(reverb);

    IXAudio2 *x = 0;
    expect(XAudio2Create(&x, 0, 1) == S_OK && x);
    Voice *m = 0;
    XAUDIO2_EFFECT_DESCRIPTOR master_effect = {&foreign, 1, 2};
    XAUDIO2_EFFECT_CHAIN master_chain = {1, &master_effect};
    expect(x->v->CreateMasteringVoice(x, &m, 2, 48000, 0, 0, &master_chain, 6) == E_NOTIMPL && !m);
    master_effect.pEffect = master_meter;
    expect(x->v->CreateMasteringVoice(x, &m, 2, 48000, 0, 0, &master_chain, 6) == S_OK && m);
    XAUDIO2_EFFECT_DESCRIPTOR widening = {wide, 1, 6};
    XAUDIO2_EFFECT_CHAIN widening_chain = {1, &widening};
    expect(m->v->SetEffectChain(m, &widening_chain) == E_INVALIDARG);

    // A submix voice takes a filter and a chain when it is created.
    Voice *submix = 0;
    XAUDIO2_EFFECT_DESCRIPTOR sub_effect = {tail_meter, 1, 2};
    XAUDIO2_EFFECT_CHAIN sub_chain = {1, &sub_effect};
    expect(x->v->CreateSubmixVoice(x, &submix, 2, 48000, USE_FILTER, 1, 0, &sub_chain) == S_OK && submix);
    XAUDIO2_VOICE_DETAILS details = {0, 0, 0, 0};
    submix->v->GetVoiceDetails(submix, &details);
    expect(details.CreationFlags == USE_FILTER && details.InputChannels == 2);
    XAUDIO2_FILTER_PARAMETERS low = {LOW_PASS, F1000, 1.0f};
    XAUDIO2_FILTER_PARAMETERS high = {HIGH_PASS, F1000, 1.0f};
    XAUDIO2_FILTER_PARAMETERS bypass = {LOW_PASS, 1.0f, 1.0f};
    XAUDIO2_FILTER_PARAMETERS read = {9, 0.0f, 0.0f};
    expect(submix->v->SetFilterParameters(submix, &high, 0) == S_OK);
    submix->v->GetFilterParameters(submix, &read);
    expect(read.Type == HIGH_PASS && read.Frequency == F1000);
    submix->v->DestroyVoice(submix);

    // A chain that widens a mono source changes its channel volume count.
    Source *surround = 0;
    expect(x->v->CreateSourceVoice(x, &surround, &mono, 0, 2.0f, 0, 0, &widening_chain) == S_OK && surround);
    float volumes[6] = {1.0f, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f};
    expect(surround->v->SetChannelVolumes(surround, 1, volumes, 0) == E_INVALIDARG);
    expect(surround->v->SetChannelVolumes(surround, 6, volumes, 0) == S_OK);
    expect(surround->v->DisableEffect(surround, 0, 0) == INVALID_CALL);
    surround->v->DestroyVoice(surround);

    // Quanta 1 to 7: a metered 12 kHz source with a voice filter.
    Source *s = 0;
    expect(x->v->CreateSourceVoice(x, &s, &mono, USE_FILTER, 2.0f, 0, 0, 0) == S_OK && s);
    check_chain_refusals(s, meter, reverb);
    XAUDIO2_EFFECT_DESCRIPTOR metered = {meter, 1, 1};
    XAUDIO2_EFFECT_CHAIN chain = {1, &metered};
    expect(s->v->SetEffectChain(s, &chain) == S_OK);
    // The chain keeps the effect alive after the creation reference is gone.
    expect(meter->v->Release(meter) == 1);
    // A refused chain keeps the previous one.
    XAUDIO2_EFFECT_DESCRIPTOR refused = {reverb, 1, 2};
    XAUDIO2_EFFECT_CHAIN refused_chain = {1, &refused};
    expect(s->v->SetEffectChain(s, &refused_chain) == E_INVALIDARG);
    check_filter_refusals(s);
    expect(s->v->SubmitSourceBuffer(s, &looping, 0) == S_OK);
    expect(s->v->Start(s, 0, 0) == S_OK);
    render(s);
    expect(levels(s, 0, 1) == S_OK);
    expect(peak[0] == 0.5f && within(rms[0], 0.353550f, 0.353557f));
    check_meter_requests(s);

    expect(s->v->SetFilterParameters(s, &low, 0) == S_OK);
    s->v->GetFilterParameters(s, &read);
    expect(read.Type == LOW_PASS && read.Frequency == F1000 && read.OneOverQ == 1.0f);
    render(s);
    render(s);
    expect(levels(s, 0, 1) == S_OK);
    expect(LOW_PASS_RMS(rms[0]) && peak[0] < 0.0047f);

    // A deferred filter change waits for CommitChanges.
    expect(s->v->SetFilterParameters(s, &high, 5) == S_OK);
    s->v->GetFilterParameters(s, &read);
    expect(read.Type == LOW_PASS);
    expect(x->v->CommitChanges(x, 5) == S_OK);
    render(s);
    s->v->GetFilterParameters(s, &read);
    expect(read.Type == HIGH_PASS);
    render(s);
    expect(levels(s, 0, 1) == S_OK);
    expect(within(rms[0], 0.380800f, 0.380880f));

    expect(s->v->SetFilterParameters(s, &bypass, 0) == S_OK);
    render(s);
    expect(levels(s, 0, 1) == S_OK);
    expect(peak[0] == 0.5f && within(rms[0], 0.353550f, 0.353557f));

    // A disabled meter passes the signal and measures nothing.
    int enabled = 7;
    expect(s->v->DisableEffect(s, 0, 0) == S_OK);
    s->v->GetEffectState(s, 0, &enabled);
    expect(enabled == 0);
    render(s);
    expect(levels(s, 0, 1) == S_OK && peak[0] == 0.0f && rms[0] == 0.0f);
    expect(s->v->EnableEffect(s, 0, 0) == S_OK);
    s->v->GetEffectState(s, 0, &enabled);
    expect(enabled == 1);
    enabled = 7;
    s->v->GetEffectState(s, 5, &enabled);
    expect(enabled == 7);
    expect(s->v->EnableEffect(s, 5, 0) == INVALID_CALL);
    expect(s->v->DisableEffect(s, 5, 0) == INVALID_CALL);
    expect(s->v->Stop(s, 0, 0) == S_OK);

    // Quanta 8 and 9: the filter of one send, measured by the mastering meter.
    Source *c = 0;
    XAUDIO2_SEND_DESCRIPTOR send = {SEND_USE_FILTER, m};
    XAUDIO2_VOICE_SENDS sends = {1, &send};
    expect(x->v->CreateSourceVoice(x, &c, &mono, 0, 2.0f, 0, &sends, 0) == S_OK && c);
    expect(c->v->SetFilterParameters(c, &low, 0) == INVALID_CALL);
    expect(c->v->SetOutputFilterParameters(c, (void *)&foreign, &low, 0) == INVALID_CALL);
    expect(c->v->SetOutputFilterParameters(c, 0, 0, 0) == E_POINTER);
    XAUDIO2_FILTER_PARAMETERS invalid = {LOW_PASS, 2.0f, 1.0f};
    expect(c->v->SetOutputFilterParameters(c, m, &invalid, 0) == E_INVALIDARG);
    expect(s->v->SetOutputFilterParameters(s, m, &low, 0) == INVALID_CALL);
    expect(c->v->SetOutputFilterParameters(c, m, &low, 0) == S_OK);
    read.Type = 9;
    c->v->GetOutputFilterParameters(c, 0, &read);
    expect(read.Type == LOW_PASS && read.Frequency == F1000);
    expect(c->v->SubmitSourceBuffer(c, &looping, 0) == S_OK);
    expect(c->v->Start(c, 0, 0) == S_OK);
    render(c);
    render(c);
    expect(levels(m, 0, 2) == S_OK);
    expect(LOW_PASS_RMS(rms[0]) && LOW_PASS_RMS(rms[1]));
    expect(c->v->Stop(c, 0, 0) == S_OK);

    // Quanta 10 to 16: a reverb followed by a meter, and its tail. The meter
    // of the destroyed submix voice is free again.
    XAUDIO2_EFFECT_DESCRIPTOR hall[2] = {{reverb, 1, 1}, {tail_meter, 1, 1}};
    XAUDIO2_EFFECT_CHAIN hall_chain = {2, hall};
    Source *r = 0;
    expect(x->v->CreateSourceVoice(x, &r, &mono, 0, 2.0f, 0, 0, &hall_chain) == S_OK && r);
    expect(r->v->GetEffectParameters(r, 0, &reverb_out, 57) == S_OK);
    expect(reverb_out.WetDryMix == 100.0f && reverb_out.DecayTime == 1.0f &&
           reverb_out.RoomFilterFreq == 5000.0f && reverb_out.HighEQGain == 8);
    reverb_defaults(&reverb_in);
    reverb_in.DecayTime = 0.05f;
    expect(r->v->SetEffectParameters(r, 0, &reverb_in, 57, 0) == E_INVALIDARG);
    reverb_defaults(&reverb_in);
    reverb_in.WetDryMix = __builtin_nanf("");
    expect(r->v->SetEffectParameters(r, 0, &reverb_in, 57, 0) == E_INVALIDARG);
    reverb_defaults(&reverb_in);
    reverb_in.ReverbDelay = 86;
    expect(r->v->SetEffectParameters(r, 0, &reverb_in, 57, 0) == E_INVALIDARG);
    reverb_defaults(&reverb_in);
    reverb_in.DecayTime = 0.5f;
    expect(r->v->SetEffectParameters(r, 0, &reverb_in, 56, 0) == E_INVALIDARG);
    expect(r->v->SetEffectParameters(r, 0, 0, 57, 0) == E_POINTER);
    expect(r->v->SetEffectParameters(r, 2, &reverb_in, 57, 0) == INVALID_CALL);
    expect(r->v->SetEffectParameters(r, 0, &reverb_in, 57, 0) == S_OK);
    expect(r->v->GetEffectParameters(r, 0, &reverb_out, 56) == E_INVALIDARG);
    expect(r->v->GetEffectParameters(r, 0, &reverb_out, 57) == S_OK && reverb_out.DecayTime == 0.5f);
    expect(r->v->SubmitSourceBuffer(r, &once, 0) == S_OK);
    expect(r->v->Start(r, 0, 0) == S_OK);
    render(r);
    render(r);
    render(r);
    expect(levels(r, 1, 1) == S_OK && peak[0] > 0.001f);
    // A plain stop discards the tail. The mastering meter still holds a level,
    // so quantum 13 is rendered and is silent.
    expect(r->v->Stop(r, 0, 0) == S_OK);
    expect(levels(r, 1, 1) == S_OK && peak[0] == 0.0f);
    render(r);
    expect(levels(m, 0, 2) == S_OK && peak[0] == 0.0f && peak[1] == 0.0f);
    // Nothing is left to change: this query renders nothing.
    render(r);
    expect(r->v->SubmitSourceBuffer(r, &once, 0) == S_OK);
    expect(r->v->Start(r, 0, 0) == S_OK);
    render(r);
    expect(r->v->Stop(r, PLAY_TAILS, 0) == S_OK);
    render(r);
    render(r);
    expect(levels(r, 1, 1) == S_OK && peak[0] > 0.001f);

    r->v->DestroyVoice(r);
    c->v->DestroyVoice(c);
    s->v->DestroyVoice(s);
    m->v->DestroyVoice(m);
    expect(x->v->Release(x) == 0);
    expect(reverb->v->Release(reverb) == 0);
    expect(wide->v->Release(wide) == 0);
    expect(master_meter->v->Release(master_meter) == 0);
    expect(tail_meter->v->Release(tail_meter) == 0);
    ExitProcess(0);
}
