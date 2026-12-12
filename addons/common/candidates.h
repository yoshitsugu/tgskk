// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"
#include <cstddef>
#include <cstdint>

// Candidate paging is decided by tgskk-frontend and reached through
// tgskk-ffi; this header names the results and applies them for the adapters.

namespace tgskk {
inline constexpr std::size_t candidatePageSize = TGSKK_CANDIDATE_PAGE_SIZE;
inline constexpr std::size_t defaultInlineCandidates =
    TGSKK_DEFAULT_INLINE_CANDIDATES;

enum class CandidateMoveKind {
  Stay = TGSKK_CANDIDATE_STAY,
  Choose = TGSKK_CANDIDATE_CHOOSE,
  Register = TGSKK_CANDIDATE_REGISTER,
  ReturnToReading = TGSKK_CANDIDATE_RETURN_TO_READING,
  Select = TGSKK_CANDIDATE_SELECT,
  Session = TGSKK_CANDIDATE_SESSION
};

struct CandidateMove {
  CandidateMoveKind kind;
  std::size_t index;
};

inline std::size_t
candidatePageStart(std::size_t selected, std::size_t inlineCount,
                   std::size_t pageSize = candidatePageSize) {
  return tgskk_candidate_page_start(selected, inlineCount, pageSize);
}

inline CandidateMove
candidatePageMove(std::size_t count, std::size_t selected,
                  std::size_t inlineCount, bool forward,
                  bool registerAtEnd = false,
                  std::size_t pageSize = candidatePageSize) {
  const auto move =
      tgskk_candidate_page_move(count, selected, inlineCount, forward ? 1 : 0,
                                registerAtEnd ? 1 : 0, pageSize);
  return {static_cast<CandidateMoveKind>(move.kind), move.index};
}

inline std::size_t candidateStep(std::size_t count, std::size_t selected,
                                 bool forward) {
  return tgskk_candidate_step(count, selected, forward ? 1 : 0);
}

// What an unmodified key does while the view is selecting, for hosts that
// show the first inlineCount candidates inline and the rest in a list. The
// caller checks view.selecting first.
inline CandidateMove candidateKey(const TgskkView &view,
                                  std::size_t inlineCount,
                                  std::uint32_t symbol) {
  const auto move = tgskk_candidate_key(view.candidate_count, view.selected,
                                        inlineCount, symbol, candidatePageSize);
  return {static_cast<CandidateMoveKind>(move.kind), move.index};
}

// Runs a Select, Choose, Register or ReturnToReading move through the host's
// session calls and returns the resulting view, or nullptr when a call fails.
// Callers handle Stay and Session first, because the hosts differ there; the
// nullptr returned for them would read as a failure.
template <typename Choose, typename Select, typename Key>
const TgskkView *applyCandidateMove(CandidateMove move, Choose &&choose,
                                    Select &&select, Key &&key) {
  switch (move.kind) {
  case CandidateMoveKind::Select:
    return select(move.index);
  case CandidateMoveKind::Choose:
    return choose(move.index);
  case CandidateMoveKind::Register:
  case CandidateMoveKind::ReturnToReading:
    if (!choose(move.index))
      return nullptr;
    // Session keys are X11 keysyms (see tgskk_session_key), ASCII for text.
    return key(move.kind == CandidateMoveKind::Register ? std::uint32_t{' '}
                                                        : std::uint32_t{'x'});
  case CandidateMoveKind::Stay:
  case CandidateMoveKind::Session:
    break;
  }
  return nullptr;
}

// The same for hosts that hold a TgskkSession directly.
inline const TgskkView *applyCandidateMove(CandidateMove move,
                                           TgskkSession *session) {
  return applyCandidateMove(
      move,
      [session](std::size_t index) {
        return tgskk_session_choose(session, index);
      },
      [session](std::size_t index) {
        return tgskk_session_select(session, index);
      },
      [session](std::uint32_t symbol) {
        return tgskk_session_key(session, symbol, 0, 0);
      });
}

// Candidate offset, cursor and page start for the current view. inlineCount=0
// shows the list from the first candidate; it is a valid setting, not a
// sentinel.
inline TgskkDisplayState
displayState(const TgskkView &view, std::size_t inlineCount,
             std::size_t pageSize = candidatePageSize) {
  return tgskk_display_state(view.selecting, view.candidate_count,
                             view.selected, inlineCount, pageSize);
}
} // namespace tgskk
