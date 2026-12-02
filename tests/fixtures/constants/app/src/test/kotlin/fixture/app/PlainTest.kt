package fixture.app

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class PlainTest {
    @Test
    fun works() {
        assertEquals(42, Plain().answer())
    }
}
