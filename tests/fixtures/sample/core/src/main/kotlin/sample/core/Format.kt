package sample.core

inline fun money(cents: Int, decorate: (String) -> String): String =
    decorate("${cents / 100}.${(cents % 100).toString().padStart(2, '0')}")
