plugins {
    `java-library`
}

repositories {
    mavenCentral()
}

dependencies {
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform {
        // The heavy tests run only when asked for: gradle test -Pheavy
        if (!providers.gradleProperty("heavy").isPresent) {
            excludeTags("heavy")
        }
    }
}
