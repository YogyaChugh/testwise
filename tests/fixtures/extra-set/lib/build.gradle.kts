plugins {
    `java-library`
}

repositories {
    mavenCentral()
}

// A second test task with a source set of its own, as a build with slow or separate tests has.
val extraTest: SourceSet = sourceSets.create("extraTest")

dependencies {
    for (configuration in listOf("testImplementation", "extraTestImplementation")) {
        add(configuration, platform("org.junit:junit-bom:6.1.3"))
        add(configuration, "org.junit.jupiter:junit-jupiter")
    }
    for (configuration in listOf("testRuntimeOnly", "extraTestRuntimeOnly")) {
        add(configuration, "org.junit.platform:junit-platform-launcher")
    }
    add("extraTestImplementation", sourceSets.main.get().output)
}

tasks.test {
    useJUnitPlatform()
}

tasks.register<Test>("extraTest") {
    useJUnitPlatform()
    testClassesDirs = extraTest.output.classesDirs
    classpath = extraTest.runtimeClasspath
}
