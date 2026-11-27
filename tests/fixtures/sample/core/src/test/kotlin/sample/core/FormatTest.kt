package sample.core

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class FormatTest {
    @Test
    fun formatsCents() {
        assertEquals("usd 3.05", money(305) { "usd $it" })
    }
}
