package shapes.core

/** Kotlin, calling Java in the same module and called by Java in the same module. */
object Area {
    fun square(side: Double): Double = side * side * Scale.factor()
}
