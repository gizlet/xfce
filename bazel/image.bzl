"""Offline ARM64 Debian install and optional XFCE captures using Gizlet OS krun."""

load("@gizlet_os//devops/bazel/krun:defs.bzl", "KRUN_ATTRS", "krun_action")

_ENV = {"LC_ALL": "C", "TZ": "UTC"}

def _desktop_impl(ctx):
    image = ctx.outputs.image
    meta = ctx.outputs.meta
    inputs = {f: f.basename for f in ctx.files.srcs}
    for f in ctx.files.mirror:
        # External File.short_path starts with ../<canonical repository name>/.
        path = f.short_path.split("/", 2)[2]
        if not path.startswith(("dists/", "pool/")):
            fail("Invalid mirror path: " + path)
        inputs[f] = "repo/" + path
    for f in ctx.files.overlay:
        if not f.short_path.startswith("desktop/overlay/"):
            fail("Invalid overlay path: " + f.short_path)
        inputs[f] = f.short_path.removeprefix("desktop/")
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = [image, meta],
        command = ["/bin/sh", "/in/build_image.sh", image.basename, meta.basename],
        env = _ENV,
        cpus = 2,
        mem = 4096,
        mnemonic = "XfceDesktop",
        progress_message = "Installing signed Debian ARM64 packages and assembling %{output}",
    )
    return [
        DefaultInfo(files = depset([image, meta])),
        OutputGroupInfo(sqfs = depset([image]), meta = depset([meta])),
    ]

desktop_image = rule(
    implementation = _desktop_impl,
    attrs = KRUN_ATTRS | {
        "image": attr.output(mandatory = True),
        "meta": attr.output(mandatory = True),
        "mirror": attr.label(mandatory = True, allow_files = True),
        "overlay": attr.label(mandatory = True, allow_files = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "srcs": attr.label_list(mandatory = True, allow_files = True),
    },
)

def _screenshots_impl(ctx):
    inputs = {f: f.basename for f in ctx.files.srcs}
    inputs[ctx.file.image] = "desktop.sqfs"
    outputs = ctx.outputs.pngs
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = outputs,
        command = ["/bin/bash", "/in/screenshots.sh"] + [f.basename for f in outputs],
        env = _ENV,
        cpus = 2,
        mem = 4096,
        mnemonic = "XfceScreenshots",
        progress_message = "Capturing an offline 1024x768 XFCE session in Xvfb",
    )
    return [DefaultInfo(files = depset(outputs))]

desktop_screenshots = rule(
    implementation = _screenshots_impl,
    attrs = KRUN_ATTRS | {
        "image": attr.label(mandatory = True, allow_single_file = True),
        "pngs": attr.output_list(mandatory = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "srcs": attr.label_list(mandatory = True, allow_files = True),
    },
)
