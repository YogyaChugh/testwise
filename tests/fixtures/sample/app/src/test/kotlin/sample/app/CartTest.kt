package sample.app

import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class CartTest {
    @Test
    fun summaryShowsTheTotalWithTax() {
        val cart = Cart()
        cart.add(250, 2)
        assertEquals("total 6.00", cart.summary())
    }
}
