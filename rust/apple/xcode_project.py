"""Generate isolated preview projects without editing the shipping projects."""
from dataclasses import dataclass
from pathlib import Path
import plistlib
import xml.etree.ElementTree as XML


@dataclass
class Target:
    key: str
    name: str
    product: str
    reference: str


PRODUCTS = {
    "extension": ("appex", "wrapper.app-extension", "app-extension"),
    "app": ("app", "wrapper.application", "application"),
    "unit": ("xctest", "wrapper.cfbundle", "bundle.unit-test"),
    "ui": ("xctest", "wrapper.cfbundle", "bundle.ui-testing"),
}


class Project:
    def __init__(self, root: Path, name: str, settings: dict):
        self.path = root / f"{name}.xcodeproj"
        self.objects = {}
        self.products = self.add("PBXGroup", name="Products", children=[], sourceTree="<group>")
        self.group = self.add("PBXGroup", children=[self.products], sourceTree="<group>")
        self.project = self.add(
            "PBXProject", buildConfigurationList=self.config(settings),
            compatibilityVersion="Xcode 14.0", developmentRegion="en", knownRegions=["en", "ko", "Base"],
            mainGroup=self.group, productRefGroup=self.products, projectDirPath="", projectRoot="", targets=[]
        )

    def add(self, kind: str, **fields) -> str:
        key = f"B{len(self.objects) + 1:023X}"
        self.objects[key] = {"isa": kind, **fields}
        return key

    def config(self, settings: dict) -> str:
        configs = []
        for name in ("Debug", "Release"):
            options = {
                "SWIFT_OPTIMIZATION_LEVEL": "-O" if name == "Release" else "-Onone",
                "ENABLE_TESTABILITY": "YES" if name == "Debug" else "NO",
                "SWIFT_ACTIVE_COMPILATION_CONDITIONS": "$(inherited) DEBUG" if name == "Debug" else "$(inherited)",
                **settings,
            }
            configs.append(self.add("XCBuildConfiguration", buildSettings=options, name=name))
        return self.add("XCConfigurationList", buildConfigurations=configs,
                        defaultConfigurationIsVisible="0", defaultConfigurationName="Release")

    def phase(self, kind: str, files: list, **settings) -> str:
        return self.add(kind, buildActionMask="2147483647", files=files,
                        runOnlyForDeploymentPostprocessing="0", **settings)

    def build_file(self, path: Path) -> str:
        types = {".swift": "sourcecode.swift", ".xcassets": "folder.assetcatalog",
                 ".json": "text.json", ".xcprivacy": "text.xml", ".strings": "text.plist.strings"}
        if path.suffix == ".strings" and path.parent.suffix == ".lproj":
            language = self.add("PBXFileReference", lastKnownFileType=types[path.suffix],
                                name=path.parent.stem, path=str(path.resolve()), sourceTree="<absolute>")
            ref = self.add("PBXVariantGroup", name=path.name, children=[language], sourceTree="<group>")
        else:
            ref = self.add("PBXFileReference", lastKnownFileType=types[path.suffix],
                           path=str(path.resolve()), sourceTree="<absolute>")
        self.objects[self.group]["children"].append(ref)
        return self.add("PBXBuildFile", fileRef=ref)

    def target(self, name: str, kind: str, settings: dict, sources: list, resources=(),
               embeds=(), depends=()) -> Target:
        suffix, explicit, product_type = PRODUCTS[kind]
        product = f"{name}.{suffix}"
        ref = self.add("PBXFileReference", explicitFileType=explicit, includeInIndex="0",
                       path=product, sourceTree="BUILT_PRODUCTS_DIR")
        self.objects[self.products]["children"].append(ref)
        phases = [self.phase("PBXSourcesBuildPhase", [self.build_file(p) for p in sources])]
        if resources:
            phases.append(self.phase("PBXResourcesBuildPhase", [self.build_file(p) for p in resources]))
        if embeds:
            embed = [self.add("PBXBuildFile", fileRef=t.reference, settings={"ATTRIBUTES": ["RemoveHeadersOnCopy"]})
                     for t in embeds]
            phases.append(self.phase("PBXCopyFilesBuildPhase", embed, name="Embed App Extensions",
                                     dstPath="", dstSubfolderSpec="13"))
        dependencies = []
        for target in (*embeds, *depends):
            proxy = self.add("PBXContainerItemProxy", containerPortal=self.project, proxyType="1",
                             remoteGlobalIDString=target.key, remoteInfo=target.name)
            dependencies.append(self.add("PBXTargetDependency", target=target.key, targetProxy=proxy))
        key = self.add("PBXNativeTarget", buildConfigurationList=self.config({"PRODUCT_NAME": name, **settings}),
                       buildPhases=phases, buildRules=[], dependencies=dependencies, name=name, productName=name,
                       productReference=ref, productType="com.apple.product-type." + product_type)
        self.objects[self.project]["targets"].append(key)
        return Target(key, name, product, ref)

    def save(self, main: Target, tests=()):
        self.path.mkdir(parents=True, exist_ok=True)
        project = {"archiveVersion": "1", "classes": {}, "objectVersion": "56",
                   "objects": self.objects, "rootObject": self.project}
        (self.path / "project.pbxproj").write_bytes(plistlib.dumps(project))

        def reference(parent, target):
            XML.SubElement(parent, "BuildableReference", BuildableIdentifier="primary",
                           BlueprintIdentifier=target.key, BuildableName=target.product,
                           BlueprintName=target.name, ReferencedContainer=f"container:{self.path.name}")

        root = XML.Element("Scheme", LastUpgradeVersion="1600", version="1.7")
        build = XML.SubElement(root, "BuildAction", parallelizeBuildables="YES", buildImplicitDependencies="YES")
        entries = XML.SubElement(build, "BuildActionEntries")
        for target in [main, *tests]:
            regular = "YES" if target is main else "NO"
            item = XML.SubElement(entries, "BuildActionEntry", buildForTesting="YES", buildForRunning=regular,
                                  buildForProfiling=regular, buildForArchiving=regular, buildForAnalyzing=regular)
            reference(item, target)
        test = XML.SubElement(root, "TestAction", buildConfiguration="Debug", shouldUseLaunchSchemeArgsEnv="YES")
        refs = XML.SubElement(test, "Testables")
        for target in tests:
            enabled = XML.SubElement(refs, "TestableReference", skipped="NO", parallelizable="NO")
            reference(enabled, target)
        launch = XML.SubElement(root, "LaunchAction", buildConfiguration="Debug")
        reference(XML.SubElement(launch, "BuildableProductRunnable", runnableDebuggingMode="0"), main)
        XML.SubElement(root, "ProfileAction", buildConfiguration="Release")
        XML.SubElement(root, "AnalyzeAction", buildConfiguration="Debug")
        XML.SubElement(root, "ArchiveAction", buildConfiguration="Release", revealArchiveInOrganizer="YES")
        folder = self.path / "xcshareddata/xcschemes"
        folder.mkdir(parents=True, exist_ok=True)
        XML.ElementTree(root).write(folder / f"{main.name}.xcscheme", encoding="UTF-8", xml_declaration=True)
