# ADR 0022: Teach shader hooks with three switchable looks

[Proposal](https://github.com/nethercore-systems/nethercore-ax/issues/134#issuecomment-7397203277) · [Owner approval](https://github.com/nethercore-systems/nethercore-ax/issues/134#issuecomment-7401332775)

Use the [approved target sheet](../design/shader-starter-targets.png) as three short examples, each with its unmodified control. First vary UV scrolling speed: the tiled water pattern moves between the two times but the plane does not. Next vary matcap strength from neutral toward the lookup texture and orbit the mesh to see the view-dependent response. Finally vary the direct-light band count on the same curved surface and compare it with smooth lighting. Hold the camera, geometry and illumination fixed within each comparison except for the variable being demonstrated.

A combined demo would show the final effects together but would obscure which hook caused a change. The CPU water targets keep the same geometry mask; the three-band target has three surface tones. These are teaching targets, not AX renders or shader signatures. #65, #66 and #70 own the runtime pieces, #73 the author guide, and #137 the runnable template once its hooks exist. Revisit the sequence if a learner cannot distinguish an individual effect from its control.
