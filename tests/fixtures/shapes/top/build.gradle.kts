// The top of the diamond: :left and :right both depend on :core.
plugins {
    `java-library`
}

dependencies {
    implementation(project(":left"))
    implementation(project(":right"))
    testImplementation(testFixtures(project(":core")))
    testImplementation(platform("org.junit:junit-bom:6.1.3"))
    testImplementation("org.junit.jupiter:junit-jupiter")
    testRuntimeOnly("org.junit.platform:junit-platform-launcher")
}

tasks.test {
    useJUnitPlatform()
}
