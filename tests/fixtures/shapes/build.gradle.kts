// Shapes a real build has that the sample does not: a diamond and a chain of modules, api and implementation
// dependencies, Java and Kotlin in one module and across modules, test fixtures, a test resource, and generated sources.
plugins {
    kotlin("jvm") version "2.2.10" apply false
}

allprojects {
    repositories {
        mavenCentral()
    }
}
