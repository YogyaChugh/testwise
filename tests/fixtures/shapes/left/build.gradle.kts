// Java on Kotlin, through an api dependency: :top compiles against :core through this one.
plugins {
    `java-library`
}

dependencies {
    api(project(":core"))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
}
