package sample.app

import sample.core.Pricing
import sample.core.money

class Cart {
    private var cents = 0

    fun add(unitCents: Int, quantity: Int) {
        cents += Pricing.total(unitCents, quantity)
    }

    fun summary(): String = money(cents) { "total $it" }
}
