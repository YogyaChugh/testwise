package fixture.lib

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class GreetingTest {
    @Test
    fun saysHello() {
        assertEquals("hello", greeting())
    }
}
