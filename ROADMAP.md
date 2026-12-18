# Cameo Craft roadmap

See [Included features](FEATURES.md) for what works today and the
[project guide](README.md) for instructions. The items below have no
release dates. The design proposals are open for discussion.

## Planned

### Draw with a pen in holder 2

Today you can save **Sketch · Tool 2** on a shape. Sending a design that
contains a Sketch shape is blocked, even if you select a different colour.
Use **Skip** for any shape you want to leave out of a blade job.

The next step is to let the CAMEO 5 Alpha draw those paths with a pen.
Before enabling this, verify that the machine identifies the pen in holder 2
and draws only the assigned paths. If the tool cannot be verified, keep the
job blocked and preserve the assignments.

[Pen support notice](https://github.com/heydemoura/cameo-craft/blob/1a363e930c546814ec9c27f51887e6b7ecaeb458/app/src/inspector.rs#L495-L516)
· [Current send checks](https://github.com/heydemoura/cameo-craft/blob/1a363e930c546814ec9c27f51887e6b7ecaeb458/app/src/main.rs#L512-L535)

## Hardware verification

### Check the 12 × 24 inch mat on a cutter

Both mat sizes are selectable, and Cameo Craft checks that the design fits
the selected area. For the 12 × 12 inch mat, it also checks that the cutter
reports the expected dimensions. For the larger mat, the app logs the
reply without enforcing a value.

Verify the reply on a CAMEO 5 Alpha with the larger mat before adding the
same check. Test both a matching reply and a mismatch that stops the job
before cutting.

[Mat dimensions and verification status](https://github.com/heydemoura/cameo-craft/blob/1a363e930c546814ec9c27f51887e6b7ecaeb458/core/src/job.rs#L34-L41)

## Design proposals

| Feature | Available today | Proposed change |
| --- | --- | --- |
| [PixScan photo alignment][later] | Place a picture and trace its outlines. | Calibrate a photo of the mat, check its scale and lock it as a reference that stays out of both the print and the cut. |
| [Print and cut warnings][later] | The page shows the cut border and reserved corners. The app flags artwork that covers a mark. | Label the printable area, cut border and reserved zones separately. Show the same overlap count and warnings in preview and before sending. |
| [Live stipple preview][stipple] | **Fill with dots** adds circles immediately. Undo removes them. | Preview the dots while changing spacing or radius. Show the count, output and any overlap before adding them. Let Cancel discard the preview. |
| [Tool and pass preview][passes] | **Cut Preview** shows blade paths for all colours or one colour. | Group paths by Cut, Sketch and Skip. Highlight the matching artwork and show the order of passes before confirmation. Mixed blade and pen jobs would need separate hardware verification. |

[later]: https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md#10--later-tools
[stipple]: https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md#13--stipple
[passes]: https://github.com/heydemoura/cameo-craft/blob/10c925b4f712a8ac1c020c8ac3e5ae861ccaff36/docs/offline-studio/Porygon-UX.md#09--sketch-and-send
