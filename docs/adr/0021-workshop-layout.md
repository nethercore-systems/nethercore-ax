# ADR 0021: Keep the Workshop inspector visible and open assets in document tabs

[Proposal](https://github.com/nethercore-systems/nethercore-ax/issues/133#issuecomment-7398568958) · [Owner approval](https://github.com/nethercore-systems/nethercore-ax/issues/133#issuecomment-7401314239)

Choose layout A in the [Workshop comparison](../design/workshop-layout.png): selection in the tree and viewport identifies the same Gate, and its typed Score stays visible as it changes from 10 to 25. Layout B gives the viewport more room with the drawer closed, but opening the drawer covers the scene. At narrow widths use a selection breadcrumb, an active document name and tab picker, and a stacked inspector.

The [document mockups](../design/workshop-preview-tabs.png) distinguish a placed object from its source. Scene edits the Gate; Mesh orbits its source mesh; Animation scrubs the clip; Sound auditions the chime. Returning to Scene restores the Gate selection. A single selection-following preview would displace the last asset under inspection. Only Run starts the separate Game player. Stop returns keyboard focus to the editor's Run control without losing the scene context.

These are illustrated targets, not AX captures or usability measurements. #25, #26 and #28 implement the editing flow under the existing application, transaction, UI and playtest contracts. No general docking system or new dependency. Revisit when testing the narrow layout with a real scene and keyboard focus.
