package sample.core

import sample.base.Limits

object Pricing {
    fun total(cents: Int, quantity: Int): Int = withTax(cents * quantity)

    fun withTax(amount: Int): Int = amount + amount * TAX_PERCENT / 100

    fun maxQuantity(): Int = Limits.MAX_ITEMS
}
