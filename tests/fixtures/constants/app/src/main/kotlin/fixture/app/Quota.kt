package fixture.app

import fixture.lib.Limits

class Quota {
    fun left(used: Int): Int = Limits.MAX - used
}
