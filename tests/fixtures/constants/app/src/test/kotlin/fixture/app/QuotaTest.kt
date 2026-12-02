package fixture.app

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class QuotaTest {
    @Test
    fun works() {
        assertEquals(3, Quota().left(2))
    }
}
