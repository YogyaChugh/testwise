package sample.app

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class BannerTest {
    @Test
    fun saysWelcome() {
        assertEquals("Welcome", Banner.text())
    }
}
