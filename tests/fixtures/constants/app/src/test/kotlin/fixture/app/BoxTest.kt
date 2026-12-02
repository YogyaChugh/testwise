package fixture.app

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class BoxTest {
    @Test
    fun works() {
        assertEquals(20, Box().capacity())
    }
}
