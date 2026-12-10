plugins {
    id("java")
    kotlin("jvm") version "2.1.0"
    id("org.jetbrains.intellij.platform") version "2.2.1"
}

group = "dev.lazyshell"
// Overridden by the release workflow (-PpluginVersion=<tag without v>).
version = providers.gradleProperty("pluginVersion").getOrElse("0.1.0")

repositories {
    mavenCentral()
    intellijPlatform { defaultRepositories() }
}

dependencies {
    intellijPlatform {
        // Plugin compatible with every JetBrains IDE (only depends on the platform module).
        create("IC", "2024.3")
        pluginVerifier()
    }
    testImplementation(kotlin("test"))
}

kotlin { jvmToolchain(21) }

intellijPlatform {
    pluginVerification {
        ides { ide("IU", "2026.2") }
    }
    pluginConfiguration {
        name = "Lazyshell"
        ideaVersion {
            sinceBuild = "243"
            untilBuild = provider { null } // no upper bound: only stable platform APIs are used
        }
    }
}

tasks.test { useJUnitPlatform() }

// The plugin has no settings page: skip the headless IDE launch that indexes them (it needs a display).
tasks.buildSearchableOptions { enabled = false }
