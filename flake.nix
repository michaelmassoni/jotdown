{
  description = "Jotdown - fast, minimal markdown notes (native GTK4 + Rust core)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      system = "x86_64-linux";
      pkgs = import nixpkgs { inherit system; };
      # Spellcheck dictionaries (NixOS has none system-wide by default; the
      # Flatpak runtime brings its own).
      dicts = pkgs.symlinkJoin {
        name = "jotdown-dicts";
        paths = with pkgs.hunspellDicts; [ en_AU en_US en_GB-ise ];
      };
    in
    {
      packages.${system}.default = pkgs.rustPlatform.buildRustPackage {
        pname = "jotdown";
        version = "0.24.0";
        src = pkgs.lib.cleanSourceWith {
          src = ./.;
          filter = path: type:
            let base = baseNameOf path; in
            !(builtins.elem base [ "target" "result" ".git" ]);
        };
        cargoLock.lockFile = ./Cargo.lock;
        cargoBuildFlags = [ "-p" "jotdown" ];
        # The GTK tests need a display; core tests run in the dev shell.
        doCheck = false;

        nativeBuildInputs = with pkgs; [ pkg-config wrapGAppsHook4 ];
        # gsettings-desktop-schemas: we read font / button layout from
        # GSettings directly (see linux/src/desktop.rs).
        buildInputs = with pkgs; [ gtk4 libadwaita glib-networking dconf gsettings-desktop-schemas ];

        preFixup = ''
          gappsWrapperArgs+=(--suffix XDG_DATA_DIRS : "${dicts}/share")
        '';

        postInstall = ''
          install -Dm644 linux/data/io.github.michaelmassoni.Jotdown.desktop \
            $out/share/applications/io.github.michaelmassoni.Jotdown.desktop
          install -Dm644 linux/data/io.github.michaelmassoni.Jotdown.metainfo.xml \
            $out/share/metainfo/io.github.michaelmassoni.Jotdown.metainfo.xml
          cp -r linux/data/icons $out/share/
        '';

        meta = {
          description = "Fast, minimal markdown notes for a plain folder of .md files";
          mainProgram = "jotdown";
          platforms = pkgs.lib.platforms.linux;
        };
      };

      apps.${system}.default = {
        type = "app";
        program = "${self.packages.${system}.default}/bin/jotdown";
      };

      devShells.${system} = {
      # Android app (android/): SDK, NDK, JDK, Gradle and cargo-ndk.
      #   nix develop .#android -c sh -c 'cd android && gradle assembleDebug'
      android =
        let
          apkgs = import nixpkgs {
            inherit system;
            config = { allowUnfree = true; android_sdk.accept_license = true; };
          };
          buildTools = "37.0.0";
          sdk = (apkgs.androidenv.composeAndroidPackages {
            platformVersions = [ "37.2" ];
            buildToolsVersions = [ buildTools ];
            includeNDK = true;
            includeEmulator = false;
            includeSystemImages = false;
          }).androidsdk;
          home = "${sdk}/libexec/android-sdk";
        in
        pkgs.mkShell {
          nativeBuildInputs = with pkgs; [ rustup cargo-ndk jdk21 gradle_9 sdk ];
          ANDROID_HOME = home;
          ANDROID_SDK_ROOT = home;
          JAVA_HOME = pkgs.jdk21.home;
          # Gradle's own aapt2 download is linked for FHS distros; use the SDK's.
          GRADLE_OPTS = "-Dorg.gradle.project.android.aapt2FromMavenOverride=${home}/build-tools/${buildTools}/aapt2";
          shellHook = ''
            export ANDROID_NDK_HOME=$(echo ${home}/ndk/*)
          '';
        };

      default = pkgs.mkShell {
        nativeBuildInputs = with pkgs; [
          pkg-config
          rustup
          wrapGAppsHook4
        ];
        buildInputs = with pkgs; [
          gtk4
          libadwaita
        ];
        # The linker doesn't always add these to the test binaries' RUNPATH
        # (it didn't on GitHub's Ubuntu runners), so make them findable.
        shellHook = ''
          export LD_LIBRARY_PATH=${pkgs.lib.makeLibraryPath (with pkgs; [ gtk4 libadwaita pango glib cairo gdk-pixbuf graphene harfbuzz vulkan-loader stdenv.cc.cc.lib ])}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}
          export XDG_DATA_DIRS=${pkgs.gsettings-desktop-schemas}/share/gsettings-schemas/${pkgs.gsettings-desktop-schemas.name}:${pkgs.gtk4}/share/gsettings-schemas/${pkgs.gtk4.name}:$XDG_DATA_DIRS:${dicts}/share
        '';
      };
      };
    };
}
