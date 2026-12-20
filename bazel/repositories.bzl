"""Locked, architecture-specific inputs for the build VM and the desktop."""

load("@gizlet_os//devops/bazel/debian:repositories.bzl", "debian_packages")

def _mirror_impl(ctx):
    # Preserve the Debian archive layout. APT sees the original signed indices
    # even though the offline repository contains only the locked .deb files.
    lock = json.decode(ctx.read(ctx.attr.lock))
    base = "https://snapshot.debian.org/archive/debian/%s/" % lock["snapshot"]
    paths = []
    downloads = []
    for name, digest in lock["indexes"].items():
        path = "dists/%s/%s" % (lock["suite"], name)
        paths.append(path)
        downloads.append(ctx.download(base + path, path, sha256 = digest, block = False))
    for binary in lock["packages"]:
        path = binary["path"]
        if not path.startswith("pool/main/") or ".." in path.split("/"):
            fail("Unexpected Debian archive path: " + path)
        paths.append(path)
        downloads.append(ctx.download(
            url = ["https://deb.debian.org/debian/" + path, base + path],
            output = path,
            sha256 = binary["sha256"],
            block = False,
        ))
    for download in downloads:
        download.wait()
    ctx.file("BUILD.bazel", """\
filegroup(
    name = "mirror",
    srcs = %s,
    visibility = ["//visibility:public"],
)
""" % repr(paths))

_mirror = repository_rule(
    implementation = _mirror_impl,
    attrs = {"lock": attr.label(mandatory = True, allow_single_file = True)},
)

def _debian_impl(module_ctx):
    debian_packages(
        name = "bookworm",
        bootstrap = True,
        lock = Label("//debian:bookworm/packages.lock.json"),
    )
    _mirror(name = "trixie", lock = Label("//debian:packages.lock.json"))
    return module_ctx.extension_metadata(reproducible = True)

debian = module_extension(implementation = _debian_impl)
