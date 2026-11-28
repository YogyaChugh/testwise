// Kotlin on Java, through an implementation dependency: :core is on the runtime classpath of :top only.
plugins {
    kotlin("jvm")
}

dependencies {
    implementation(project(":core"))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
}
