// SPDX-License-Identifier: GPL-3.0-or-later
#pragma once
#include "tgskk.h"
#include <cstddef>
#include <cstdint>

// Candidate paging is decided by tgskk-frontend and reached through
// tgskk-ffi; this header only names the results for the adapters.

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
