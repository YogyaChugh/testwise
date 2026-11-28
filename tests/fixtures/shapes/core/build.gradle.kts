// Java and Kotlin in one module; test fixtures that the tests of another module use.
plugins {
    kotlin("jvm")
    `java-library`
    `java-test-fixtures`
}

dependencies {
    api(project(":base"))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
}
