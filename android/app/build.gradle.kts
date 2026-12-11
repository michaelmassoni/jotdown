import javax.inject.Inject
import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

// Kept in step with Cargo.toml by build-aux/bump-version.sh.
val appVersion = "0.33.0"

android {
    namespace = "io.github.michaelmassoni.jotdown"
    compileSdk { version = release(37) { minorApiLevel = 2 } }
    buildToolsVersion = "37.0.0"

    defaultConfig {
        applicationId = "io.github.michaelmassoni.Jotdown"
        minSdk = 31
        targetSdk = 37
        versionName = appVersion
        // 1.2.3 -> 10203
        versionCode = appVersion.split(".").map { it.toInt() }
            .let { (a, b, c) -> a * 10000 + b * 100 + c }
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    val keystore = System.getenv("JOTDOWN_KEYSTORE")
    if (keystore != null) {
        signingConfigs.create("release") {
            storeFile = file(keystore)
            storePassword = System.getenv("JOTDOWN_KEYSTORE_PASSWORD")
            keyAlias = System.getenv("JOTDOWN_KEY_ALIAS") ?: "jotdown"
            keyPassword = System.getenv("JOTDOWN_KEYSTORE_PASSWORD")
        }
    }

    buildTypes {
        release {
            // CI release builds sign with the release key (JOTDOWN_KEYSTORE etc.,
            // see .github/workflows/release.yml); local builds use the debug key.
            signingConfig = signingConfigs.findByName("release") ?: signingConfigs.getByName("debug")
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    buildFeatures { compose = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

dependencies {
    val bom = platform("androidx.compose:compose-bom:2026.12.00")
    implementation(bom)
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui")
    // UniFFI's Kotlin bindings call the Rust library through JNA.
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    // WebDAV for OpenCloud sync (HttpURLConnection rejects PROPFIND/MOVE).
    implementation("com.squareup.okhttp3:okhttp:5.5.1")
    // Background OpenCloud sync.
    implementation("androidx.work:work-runtime:2.12.0")

    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
    androidTestImplementation("androidx.test:runner:1.7.0")
}

/**
 * Builds ../ffi for each ABI with cargo-ndk, then generates the Kotlin
 * bindings from the built library. Needs the `android` devShell.
 */
abstract class CargoNdk @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:InputFiles abstract val sources: ConfigurableFileCollection
    @get:Internal abstract val ffiDir: DirectoryProperty
    @get:OutputDirectory abstract val jniLibs: DirectoryProperty
    @get:OutputDirectory abstract val bindings: DirectoryProperty

    @TaskAction
    fun run() {
        val ffi = ffiDir.get().asFile
        exec.exec {
            workingDir = ffi
            commandLine(
                "cargo", "ndk", "-t", "arm64-v8a", "-t", "x86_64",
                "-o", jniLibs.get().asFile.path, "build", "--release", "-p", "jotdown-ffi",
            )
        }
        // The release libraries are stripped of UniFFI's metadata, so read it
        // from an unstripped host build.
        exec.exec {
            workingDir = ffi
            commandLine("cargo", "build", "-q", "-p", "jotdown-ffi")
        }
        exec.exec {
            workingDir = ffi
            commandLine(
                "cargo", "run", "-q", "-p", "uniffi-bindgen", "--", "generate",
                "--library", "target/debug/libjotdown_ffi.so",
                "--language", "kotlin", "--no-format", "--out-dir", bindings.get().asFile.path,
            )
        }
    }
}

val ffi = rootProject.layout.projectDirectory.dir("../ffi")
val cargoNdk = tasks.register<CargoNdk>("cargoNdk") {
    ffiDir.set(ffi)
    sources.from(
        fileTree(ffi) { include("src/**", "uniffi-bindgen/**", "Cargo.*"); exclude("target/**") },
        fileTree(ffi.dir("../core")) { include("src/**", "Cargo.toml") },
    )
    jniLibs.set(layout.buildDirectory.dir("generated/cargo/jniLibs"))
    bindings.set(layout.buildDirectory.dir("generated/cargo/kotlin"))
}

androidComponents {
    onVariants { variant ->
        variant.sources.jniLibs?.addGeneratedSourceDirectory(cargoNdk, CargoNdk::jniLibs)
        variant.sources.kotlin?.addGeneratedSourceDirectory(cargoNdk, CargoNdk::bindings)
    }
}
