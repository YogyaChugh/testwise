plugins {
    kotlin("jvm")
}

dependencies {
    api(project(":core"))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
    // The optional tests of CartTest run only when the build is given -Poptional.
    systemProperty("fixture.optional", providers.gradleProperty("optional").isPresent.toString())
    // A folder of another module that these tests read.
    inputs.dir(file("../core/data"))
    // A path of this checkout, written as Gradle writes it (with backslashes on Windows): it must not tell two copies apart.
    systemProperty("fixture.root", rootDir.absolutePath)
}
