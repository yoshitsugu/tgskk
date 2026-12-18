#ifndef TGSKK_H
#define TGSKK_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct TgskkZenz TgskkZenz;
typedef struct TgskkSkkserv TgskkSkkserv;
typedef struct TgskkRuntime TgskkRuntime;
typedef struct TgskkSession TgskkSession;

enum TgskkModifier {
  TGSKK_MOD_SHIFT = 1,
  TGSKK_MOD_CONTROL = 4,
  TGSKK_MOD_ALT = 8
};
enum TgskkKey {
  TGSKK_KEY_BACKSPACE = 0xff08,
  TGSKK_KEY_TAB = 0xff09,
  TGSKK_KEY_RETURN = 0xff0d,
  TGSKK_KEY_ESCAPE = 0xff1b,
  TGSKK_KEY_LEFT = 0xff51,
  TGSKK_KEY_UP = 0xff52,
  TGSKK_KEY_RIGHT = 0xff53,
  TGSKK_KEY_DOWN = 0xff54,
  TGSKK_KEY_PAGE_UP = 0xff55,
  TGSKK_KEY_PAGE_DOWN = 0xff56
};

/* Candidate paging policy owned by Rust (crates/tgskk-frontend). The values
 * are mirrored by Rust tests that read this header, so keep them as plain
 * enumerators; they are compile-time constants for C++ adapters. */
enum TgskkCandidatePolicy {
  TGSKK_CANDIDATE_PAGE_SIZE = 7,
  TGSKK_DEFAULT_INLINE_CANDIDATES = 4
};

enum TgskkCandidateMoveKind {
  TGSKK_CANDIDATE_STAY = 0,
  TGSKK_CANDIDATE_CHOOSE = 1,
  TGSKK_CANDIDATE_REGISTER = 2,
  TGSKK_CANDIDATE_RETURN_TO_READING = 3,
  /* Only from tgskk_candidate_key: select index, or let the session handle the
   * key. */
  TGSKK_CANDIDATE_SELECT = 4,
  TGSKK_CANDIDATE_SESSION = 5
};

typedef struct TgskkCandidateMove {
  uint8_t kind; /* enum TgskkCandidateMoveKind */
  size_t index;
} TgskkCandidateMove;

typedef struct TgskkModeColors {
  uint32_t background;
  uint32_t foreground;
  uint32_t border;
} TgskkModeColors;

/* All handles and their functions must stay on the creating thread. Sessions
 * share dictionary data, but never share composition state. A runtime may be
 * freed after its sessions have been created. Non-null pointers must be valid;
 * strings passed in must be NUL-terminated UTF-8. Free each handle exactly
 * once. */
TgskkRuntime *tgskk_runtime_new(const char *dictionary, const char *encoding,
                                const char *user_dictionary, char **error);
/* Create a runtime with another base dictionary, sharing the existing user
 * dictionary and its saver. Both runtimes stay on the same owner thread. */
TgskkRuntime *tgskk_runtime_with_dictionary(const TgskkRuntime *runtime,
                                            const char *dictionary,
                                            const char *encoding, char **error);
void tgskk_runtime_free(TgskkRuntime *runtime);
/* Startup only, before creating sessions. Adds a read-only user snapshot in
 * front of the base dictionary when another broker owns the writer lock. */
uint8_t tgskk_runtime_prepend_readonly(TgskkRuntime *runtime, const char *path,
                                       const char *encoding, char **error);
typedef struct TgskkSaver TgskkSaver;
/* Create once at startup: copies the initial user dictionary, then transfers
 * coalesced entry changes to a single disk writer. tick never waits for disk.
 * All saver calls stay on the runtime's owner thread; it may outlive runtime.
 * Never combine with runtime_save or another writer of the same file.
 * idle returns 1 when the latest changes are durable, 0 while work remains.
 * free joins the writer; use only at shutdown, after a successful idle check.
 */
TgskkSaver *tgskk_runtime_saver_new(const TgskkRuntime *runtime, char **error);
uint8_t tgskk_saver_tick(TgskkSaver *saver, char **error);
uint8_t tgskk_saver_idle(const TgskkSaver *saver);
void tgskk_saver_free(TgskkSaver *saver);
/* Save is for the host's save/shutdown hook, never the key-event path. */
uint8_t tgskk_runtime_save(TgskkRuntime *runtime, char **error);
void tgskk_string_free(char *string);

/* Error outputs are newly allocated strings, or NULL on success, and must be
 * released with tgskk_string_free. NULL user_dictionary disables persistence.
 */
TgskkSession *tgskk_session_new(const TgskkRuntime *runtime, char **error);
void tgskk_session_free(TgskkSession *session);

/* Loading and scoring run off the input thread. Status: 0 loading, 1 ready,
 * 2 unavailable. A session retains the worker after this handle is freed.
 * NULL in set_zenz disables assistance without changing composition. */
TgskkZenz *tgskk_zenz_new(const char *executable, const char *model,
                          char **error);
void tgskk_zenz_free(TgskkZenz *zenz);
uint8_t tgskk_zenz_status(const TgskkZenz *zenz);
/* Each error is returned once. Free non-NULL strings with tgskk_string_free. */
char *tgskk_zenz_take_error(const TgskkZenz *zenz);
uint8_t tgskk_session_set_zenz(TgskkSession *session, const TgskkZenz *zenz);
/* Call before each key with bounded text strictly left and right of the caret.
 * Both strings are required unless enabled=0, which invalidates pending work
 * and clears both contexts, including for sensitive fields. Neither function
 * performs inference or waits for the worker. */
uint8_t tgskk_session_context(TgskkSession *session, const char *left,
                              const char *right, uint8_t enabled);

/* Surrounding text owned by Rust for adapters that do not re-read it per key.
 * These four operations are the whole surrounding-text interface: no borrowed
 * string is returned, so no pointer lifetime or NUL terminator crosses this
 * boundary. Adapters report what the host gave them; Rust decides whether a
 * host snapshot replaces a newer local commit, when a commit is appended,
 * truncation (96 chars left, 32 chars right up to the first line break) and
 * when the AI context is enabled or disabled.
 *
 * Do not mix these with tgskk_session_context on the same session: that raw
 * call is for adapters (Windows) that read the surrounding text themselves on
 * every key and is not aware of this state.
 *
 * Every function returns 1 on success and 0 for a NULL or poisoned session or
 * a NULL / invalid UTF-8 string, which leaves the state unchanged and stores
 * the reason for session_error. Call only from the session's creating thread.
 */
/* left is the text before the caret without truncation, right the text after.
 * With valid=0 the host has no surrounding text and left/right must be NULL. */
uint8_t tgskk_session_observe_surrounding(TgskkSession *session,
                                          const char *left, const char *right,
                                          uint8_t valid);
/* Append committed text left of the caret. Ignored in sensitive fields. */
uint8_t tgskk_session_commit_surrounding(TgskkSession *session,
                                         const char *text);
/* IBus reset: restore the host snapshot, or forget when not permitted. */
uint8_t tgskk_session_reset_to_snapshot(TgskkSession *session);
/* Drop the surrounding state and disable AI context. */
uint8_t tgskk_session_forget_surrounding(TgskkSession *session);
/* Set the host focus/sensitivity/selection and AI setting. network (SKK
 * server) permission is saved; the return value is the AI permission:
 * 1 allowed, 0 not allowed, -1 NULL or poisoned session. AI is also denied
 * while set_capability reports no surrounding text; the network permission
 * is not. */
int8_t tgskk_session_set_permission(TgskkSession *session, uint8_t focused,
                                    uint8_t sensitive, uint8_t selection,
                                    uint8_t ai_enabled);
/* Whether the host supports surrounding text (IBus
 * IBUS_CAP_SURROUNDING_TEXT); starts 0. While 0, set_permission denies AI and
 * the adapter forgets the text. Adapters report it before the permission and
 * again when they rebuild a session they freed. Returns 1, or 0 for a NULL or
 * poisoned session (the flag is unchanged). The next set_permission publishes
 * the resulting state, so call it after this one like any other context update.
 */
uint8_t tgskk_session_set_capability(TgskkSession *session, uint8_t available);

/* Custom SKK server workers start idle. The Google worker starts its --stdio
 * helper (UTF-8) at once, and the helper connects to Google without sending a
 * reading. Only conversions with no local candidates may wait (0..1000 ms);
 * DNS, network and helper IPC run on the worker thread. Custom servers use
 * euc-jp or utf-8. Only the reading is transmitted, never text around the
 * caret. Sessions retain the worker after the handle is freed. NULL in
 * set_skkserv disables it without changing composition or the local AI
 * provider. */
TgskkSkkserv *tgskk_skkserv_google_new(const char *executable, uint32_t wait_ms,
                                       char **error);
TgskkSkkserv *tgskk_skkserv_custom_new(const char *host, uint16_t port,
                                       const char *encoding, uint32_t wait_ms,
                                       char **error);
void tgskk_skkserv_free(TgskkSkkserv *server);
char *tgskk_skkserv_take_error(const TgskkSkkserv *server);
uint8_t tgskk_session_set_skkserv(TgskkSession *session,
                                  const TgskkSkkserv *server);
/* Permission starts disabled and is revoked by reset, unhandled keys, and
 * set_skkserv. Set before each key according to focus/sensitivity/selection,
 * independently of AI context. Disabled permission also bypasses the cache. */
uint8_t tgskk_session_network_allowed(TgskkSession *session, uint8_t allowed);

typedef struct TgskkView {
  uint8_t consumed;
  uint8_t mode_changed;
  uint8_t selecting;
  uint8_t zenz_applied;
  size_t selected;
  size_t candidate_count;
  const char *committed;
  const char *preedit;
  const char *mode_label;
} TgskkView;

/* Side-effect-free eligibility query: 1 means call key(), whose consumed flag
 * remains authoritative; commands can have effects while passing a key through.
 * 0 means ineligible, -1 means failure: read session_error and discard session.
 * Does not advance input or invalidate a borrowed view; panic poisons session.
 */
int8_t tgskk_session_may_process(TgskkSession *session, uint32_t keysym,
                                 uint32_t modifiers);
/* Returned views and strings are borrowed until the next key/select/reset/free
 * on that session. NULL means failure; read session_error and discard the
 * session. A Rust panic poisons the session and is contained at this boundary.
 * Modifiers use XKB bits; keysym uses X11/XKB numeric values (ASCII for text).
 * Release events are unconsumed and leave the composition unchanged. */
const TgskkView *tgskk_session_key(TgskkSession *session, uint32_t keysym,
                                   uint32_t modifiers, uint8_t release);
const TgskkView *tgskk_session_select(TgskkSession *session, size_t index);
/* Move the highlighted candidate without committing it. */
const TgskkView *tgskk_session_choose(TgskkSession *session, size_t index);
/* Discards all uncommitted input, including nested registration, on focus loss.
 */
const TgskkView *tgskk_session_reset(TgskkSession *session);
/* Discard composition and set mode: 0 hiragana, 1 katakana, 2 half-width kana,
 * 3 full-width ASCII, 4 ASCII. Invalid values fail without changing input. */
const TgskkView *tgskk_session_set_mode(TgskkSession *session, uint8_t mode);
/* Host capability, default off. For zero-wait server requests, preserve reading
 * and okuri while fetching rather than enter registration. The host must allow
 * another explicit conversion and an escape to registration if the server
 * fails. Reset preserves this host policy; permission remains independently
 * per-key. */
uint8_t tgskk_session_defer_missing(TgskkSession *session, uint8_t enabled);
/* Last action queued an unfinished missing-candidate lookup (wait=0 hosts).
 * This does not poll, queue, or wait for network work. */
uint8_t tgskk_session_lookup_pending(const TgskkSession *session);
const TgskkView *tgskk_session_view(const TgskkSession *session);
const char *tgskk_session_error(const TgskkSession *session);
const char *tgskk_candidate_text(const TgskkSession *session, size_t index);
const char *tgskk_candidate_annotation(const TgskkSession *session,
                                       size_t index);

/* Pure candidate paging, same results as the previous C++ helpers. No handle
 * is involved; any thread may call these. A zero page_size never pages. */
size_t tgskk_candidate_page_start(size_t selected, size_t inline_count,
                                  size_t page_size);
/* register_at_end makes a forward move past the last page return
 * TGSKK_CANDIDATE_REGISTER with the last candidate index. */
TgskkCandidateMove tgskk_candidate_page_move(size_t count, size_t selected,
                                             size_t inline_count,
                                             uint8_t forward,
                                             uint8_t register_at_end,
                                             size_t page_size);
size_t tgskk_candidate_step(size_t count, size_t selected, uint8_t forward);
/* What an unmodified key (keysym) does while the session is selecting and
 * candidate `selected` of `count` is chosen, for hosts that show the first
 * `inline_count` candidates inline and the rest in a list. Page Up/Down are
 * always consumed and page like tgskk_candidate_page_move; Space (registering
 * past the last page), x and the digits 1 to `page_size` (at most 9 is
 * meaningful) act only on the visible list; Up and Down step. count=0 gives
 * SESSION. STAY is a consumed key that changes nothing. SESSION's index
 * carries no meaning. */
TgskkCandidateMove tgskk_candidate_key(size_t count, size_t selected,
                                       size_t inline_count, uint32_t symbol,
                                       size_t page_size);

/* Where the candidate list is shown. visible: the list replaces inline
 * candidates; offset: first candidate index in the list; cursor: selected
 * relative to offset; page_start: first candidate of the page. inline_count=0
 * is a valid setting (the list starts at the first candidate), not "unset".
 * No handle is involved; any thread may call. */
typedef struct TgskkDisplayState {
  uint8_t visible;
  size_t offset;
  size_t cursor;
  size_t page_start;
} TgskkDisplayState;
TgskkDisplayState tgskk_display_state(uint8_t selecting, size_t count,
                                      size_t selected, size_t inline_count,
                                      size_t page_size);

/* Colors for the label bytes [label, label + length); the label needs no NUL
 * terminator, is compared as-is and need not be UTF-8. NULL selects the
 * default colors, including NULL with a non-zero length. The bytes are only
 * read for the duration of the call. */
TgskkModeColors tgskk_mode_colors(const char *label, size_t length);

#ifdef __cplusplus
}
#endif
#endif
