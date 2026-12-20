"""Offline ARM64 Debian install, packaging and captures using Gizlet OS krun."""

load("@gizlet_os//devops/bazel/krun:defs.bzl", "KRUN_ATTRS", "krun_action")

def _stage_impl(ctx):
    inputs = {f: f.basename for f in ctx.files.srcs + [ctx.file.script]}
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
    outputs = ctx.outputs.outs
    krun_action(
        ctx,
        root_disk = ctx.file.root,
        inputs = inputs,
        outputs = outputs,
        command = ["/bin/bash", "/in/" + ctx.file.script.basename] + [f.basename for f in outputs],
        env = {"LC_ALL": "C", "TZ": "UTC"},
        cpus = 2,
        mem = 4096,
        mnemonic = ctx.attr.mnemonic,
        progress_message = ctx.attr.progress_message,
    )
    return [DefaultInfo(files = depset(outputs))]

desktop_stage = rule(
    implementation = _stage_impl,
    attrs = KRUN_ATTRS | {
        "mirror": attr.label(allow_files = True),
        "mnemonic": attr.string(mandatory = True),
        "outs": attr.output_list(mandatory = True),
        "overlay": attr.label(allow_files = True),
        "progress_message": attr.string(mandatory = True),
        "root": attr.label(mandatory = True, allow_single_file = True),
        "script": attr.label(mandatory = True, allow_single_file = [".sh"]),
        "srcs": attr.label_list(mandatory = True, allow_files = True),
    },
)
