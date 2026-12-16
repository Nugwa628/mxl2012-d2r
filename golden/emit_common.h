// Deterministic TSV writers for golden emitters (stdout, LF line endings, no locale).
#pragma once

#include <cstdint>
#include <iostream>
#include <stdexcept>
#include <string>
#include <string_view>
#include <type_traits>

#ifndef GOLDEN_ORACLE_SHA
#error "GOLDEN_ORACLE_SHA is defined by run_golden.py; compile emitters through it"
#endif

namespace golden {

inline constexpr const char* oracle_sha = GOLDEN_ORACLE_SHA;

namespace detail {

inline void write_cell(std::string_view s) {
    if (s.find_first_of("\t\r\n") != std::string_view::npos)
        throw std::invalid_argument("golden: cell contains TAB, CR or LF");
    std::cout << s;
}

template <class T, std::enable_if_t<std::is_integral_v<T>, int> = 0>
inline void write_cell(T v) {
    if constexpr (std::is_signed_v<T>) std::cout << static_cast<std::int64_t>(v);
    else std::cout << static_cast<std::uint64_t>(v);
}

template <class... Ts>
inline void write_line(const Ts&... cells) {
    bool first = true;
    ((std::cout << (first ? "" : "\t"), first = false, write_cell(cells)), ...);
    std::cout << '\n';
}

}  // namespace detail

// First line of every table: "# oracle <sha> <relpath>" (relpath is relative to the oracle root).
inline void write_oracle_header(std::string_view sha, std::string_view relpath) {
    detail::write_line(std::string("# oracle ").append(sha).append(" ").append(relpath));
}

template <class... Cols>
inline void write_header(const Cols&... cols) { detail::write_line(std::string_view(cols)...); }

template <class... Vals>
inline void write_row(const Vals&... vals) { detail::write_line(vals...); }

}  // namespace golden
