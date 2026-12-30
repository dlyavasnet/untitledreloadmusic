// Measures only the WebKit GPU process belonging to the Spotify web view.
#import <CoreAudio/CoreAudio.h>
#import <CoreAudio/AudioHardwareTapping.h>
#import <CoreAudio/CATapDescription.h>
#import <Foundation/Foundation.h>
#include <dlfcn.h>
#include <math.h>
#include <stdatomic.h>

void spotify_keep_active(void) {
    static id activity;
    if (activity == nil) {
        activity = [[NSProcessInfo processInfo]
            beginActivityWithOptions:NSActivityUserInitiatedAllowingIdleSystemSleep
            reason:@"Keep the embedded Spotify player connected"];
    }
}

void spotify_log_event(const char *message) {
    NSLog(@"[Untitled Spotify] %@", [NSString stringWithUTF8String:message]);
}

typedef struct {
    double b0, b1, b2, a1, a2;
} Filter;

typedef struct {
    double z1, z2;
} FilterState;

typedef struct {
    AudioObjectID tap, device;
    AudioDeviceIOProcID io;
    OSStatus (*destroyTap)(AudioObjectID);
    Filter shelf, highPass;
    FilterState shelfState[2], highPassState[2];
    unsigned frames, window;
    double energy;
    float peak;
    _Atomic uint64_t reading;
} SpotifyMeter;

pid_t spotify_audio_pid(void *view) {
    id webView = (__bridge id)view;
    // WebKit exposes no public audio process identifier. Probe this particular
    // view's selector so that an unavailable identifier never widens the tap.
    SEL selector = NSSelectorFromString(@"_gpuProcessIdentifier");
    if (![webView respondsToSelector:selector]) return 0;
    pid_t (*getPID)(id, SEL) = (void *)[webView methodForSelector:selector];
    return getPID(webView, selector);
}

static double filterSample(Filter filter, FilterState *state, double sample) {
    double output = filter.b0 * sample + state->z1;
    state->z1 = filter.b1 * sample - filter.a1 * output + state->z2;
    state->z2 = filter.b2 * sample - filter.a2 * output;
    return output;
}

// ITU-R BS.1770 K-weighting, adapted to the tap's sample rate.
static void configureWeighting(SpotifyMeter *meter, double rate) {
    double k = tan(M_PI * 1681.974450955533 / rate);
    double q = 0.7071752369554196;
    double high = pow(10, 3.999843853973347 / 20);
    double mid = pow(high, 0.4996667741545416);
    double a0 = 1 + k / q + k * k;
    meter->shelf = (Filter){
        (high + mid * k / q + k * k) / a0,
        2 * (k * k - high) / a0,
        (high - mid * k / q + k * k) / a0,
        2 * (k * k - 1) / a0,
        (1 - k / q + k * k) / a0
    };
    k = tan(M_PI * 38.13547087602444 / rate);
    q = 0.5003270373238773;
    a0 = 1 + k / q + k * k;
    meter->highPass = (Filter){1, -2, 1, 2 * (k * k - 1) / a0, (1 - k / q + k * k) / a0};
    meter->window = (unsigned)(rate / 2);
}

static OSStatus measure(AudioObjectID device, const AudioTimeStamp *now,
                        const AudioBufferList *input, const AudioTimeStamp *inputTime,
                        AudioBufferList *output, const AudioTimeStamp *outputTime, void *context) {
    (void)device;
    (void)now;
    (void)inputTime;
    (void)output;
    (void)outputTime;
    SpotifyMeter *meter = context;
    if (!input || input->mNumberBuffers == 0) return noErr;
    unsigned channels = 0;
    unsigned frames = UINT32_MAX;
    for (unsigned i = 0; i < input->mNumberBuffers; i++) {
        const AudioBuffer *buffer = &input->mBuffers[i];
        if (!buffer->mData || !buffer->mNumberChannels) return noErr;
        frames = MIN(frames, buffer->mDataByteSize / sizeof(float) / buffer->mNumberChannels);
        channels += buffer->mNumberChannels;
    }
    if (channels != 2) return noErr;

    for (unsigned frame = 0; frame < frames; frame++) {
        unsigned channel = 0;
        for (unsigned i = 0; i < input->mNumberBuffers; i++) {
            const AudioBuffer *buffer = &input->mBuffers[i];
            const float *samples = (const float *)buffer->mData + frame * buffer->mNumberChannels;
            for (unsigned j = 0; j < buffer->mNumberChannels; j++, channel++) {
                float sample = samples[j];
                meter->peak = fmaxf(meter->peak, fabsf(sample));
                double weighted = filterSample(meter->shelf, &meter->shelfState[channel], sample);
                weighted = filterSample(meter->highPass, &meter->highPassState[channel], weighted);
                meter->energy += weighted * weighted;
            }
        }
        if (++meter->frames >= meter->window) {
            union { float values[2]; uint64_t bits; } reading = {
                .values = {(float)(meter->energy / meter->frames), meter->peak}
            };
            atomic_store_explicit(&meter->reading, reading.bits, memory_order_relaxed);
            meter->frames = 0;
            meter->energy = 0;
            meter->peak = 0;
        }
    }
    return noErr;
}

void spotify_meter_close(SpotifyMeter *meter) {
    if (meter->io) {
        AudioDeviceStop(meter->device, meter->io);
        AudioDeviceDestroyIOProcID(meter->device, meter->io);
    }
    if (meter->device) AudioHardwareDestroyAggregateDevice(meter->device);
    if (meter->tap) meter->destroyTap(meter->tap);
    free(meter);
}

SpotifyMeter *spotify_meter_open(pid_t pid, bool *waiting) {
    *waiting = false;
    OSStatus (*createTap)(CATapDescription *, AudioObjectID *) =
        dlsym(RTLD_DEFAULT, "AudioHardwareCreateProcessTap");
    OSStatus (*destroyTap)(AudioObjectID) = dlsym(RTLD_DEFAULT, "AudioHardwareDestroyProcessTap");
    Class tapClass = NSClassFromString(@"CATapDescription");
    if (createTap && destroyTap && tapClass) {
        @autoreleasepool {
            AudioObjectPropertyAddress address = { kAudioHardwarePropertyTranslatePIDToProcessObject,
                kAudioObjectPropertyScopeGlobal, kAudioObjectPropertyElementMain };
            AudioObjectID process = kAudioObjectUnknown;
            UInt32 size = sizeof(process);
            OSStatus status = AudioObjectGetPropertyData(kAudioObjectSystemObject, &address,
                sizeof(pid), &pid, &size, &process);
            if (status != noErr || process == kAudioObjectUnknown) {
                *waiting = true;
                return NULL;
            }
            SpotifyMeter *meter = calloc(1, sizeof(*meter));
            if (!meter) return NULL;
            atomic_init(&meter->reading, 0);
            meter->destroyTap = destroyTap;
            CATapDescription *tap = [[tapClass alloc] initStereoMixdownOfProcesses:@[@(process)]];
            tap.name = @"Untitled Reload Spotify";
            tap.UUID = NSUUID.UUID;
            tap.privateTap = YES;
            tap.muteBehavior = CATapUnmuted;
            if (createTap(tap, &meter->tap) == noErr) {
                address.mSelector = kAudioTapPropertyFormat;
                AudioStreamBasicDescription format = {0};
                size = sizeof(format);
                status = AudioObjectGetPropertyData(meter->tap, &address, 0, NULL, &size, &format);
                if (status == noErr && format.mChannelsPerFrame == 2 && format.mSampleRate >= 8000 &&
                    format.mFormatID == kAudioFormatLinearPCM && format.mBitsPerChannel == 32 &&
                    (format.mFormatFlags & kAudioFormatFlagIsFloat)) {
                    configureWeighting(meter, format.mSampleRate);
                    NSDictionary *device = @{
                        @kAudioAggregateDeviceNameKey: @"Untitled Reload Spotify Meter",
                        @kAudioAggregateDeviceUIDKey: NSUUID.UUID.UUIDString,
                        @kAudioAggregateDeviceIsPrivateKey: @YES,
                        @kAudioAggregateDeviceTapAutoStartKey: @YES,
                        @kAudioAggregateDeviceTapListKey: @[@{
                            @kAudioSubTapUIDKey: tap.UUID.UUIDString,
                            @kAudioSubTapDriftCompensationKey: @YES
                        }]
                    };
                    status = AudioHardwareCreateAggregateDevice((__bridge CFDictionaryRef)device, &meter->device);
                    if (status == noErr &&
                        AudioDeviceCreateIOProcID(meter->device, measure, meter, &meter->io) == noErr &&
                        AudioDeviceStart(meter->device, meter->io) == noErr) return meter;
                }
            }
            spotify_meter_close(meter);
        }
    }
    return NULL;
}

bool spotify_meter_read(SpotifyMeter *meter, float *energy, float *peak) {
    union { float values[2]; uint64_t bits; } reading = {
        .bits = atomic_exchange_explicit(&meter->reading, 0, memory_order_relaxed)
    };
    if (!reading.bits || !isfinite(reading.values[0]) || !isfinite(reading.values[1])) return false;
    *energy = reading.values[0];
    *peak = reading.values[1];
    return true;
}
