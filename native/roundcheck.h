#ifndef ROUNDCHECK_H
#define ROUNDCHECK_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct RcJob {
    uint32_t slot, speed;
    char sha256[65];
} RcJob;

typedef struct RcSeat {
    uint32_t rec, hp;
    int32_t face, x, y, tension, burst, risc;
    char act[192];
} RcSeat;

typedef struct RcFrame {
    uint64_t qpc, qpc_freq;
    uint32_t round, game_frame;
    RcSeat p1, p2;
} RcFrame;

/* Offline only. Use default C packing and a single ordered callback stream.
   Poll a trusted local directory with hard link support. On 1, verify the
   source digest before playback. 0 means no new job, negative means error. */
int32_t rc_poll(const char *root_utf8, RcJob *out);

/* Zero-initialize the whole frame. Supply NUL-terminated UTF-8 action names.
   Call once per simulation step, starting at frame 0 or 1 across all rounds.
   On error, abort the job. All calls below return 0 on success, negative on error. */
int32_t rc_frame(const RcFrame *frame);

/* Only finish after natural completion, using the host's independent step count. */
int32_t rc_finish(uint32_t actual_slot, uint32_t actual_speed, uint32_t expected_rows);
int32_t rc_abort(void);

#ifdef __cplusplus
}
#endif
#endif
