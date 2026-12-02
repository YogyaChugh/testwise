package fixture.app

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class DoublerTest {
    @Test
    fun works() {
        assertEquals(8, Doubler().of(4))
    }
}
