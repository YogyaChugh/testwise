package sample.app

import org.junit.jupiter.api.Assumptions.assumeTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.Assertions.assertEquals

class CartTest {
    @Test
    fun summaryShowsTheTotalWithTax() {
        val cart = Cart()
        cart.add(250, 2)
        assertEquals("total 6.00", cart.summary())
    }

    // Runs only when Gradle is given -Poptional, like a project's slow tests.
    @Test
    fun optionalOnly() {
        assumeTrue(System.getProperty("fixture.optional") == "true")
        assertEquals(1, 1)
    }
}
