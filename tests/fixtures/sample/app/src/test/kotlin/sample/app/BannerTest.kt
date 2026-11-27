package sample.app

import org.junit.jupiter.api.Nested
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

// The tests sit in a nested class: the outer class has none of its own.
class BannerTest {
    @Nested
    inner class TheText {
        @Test
        fun saysWelcome() {
            assertEquals("Welcome", Banner.text())
        }
    }
}
