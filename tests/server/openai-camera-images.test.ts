import { describe, expect, it, vi } from "vitest";

import { OpenaiCameraImageClient } from "../../server/lib/openaiCameraImages";
import { getOpenaiCameraDefinitions } from "../../server/lib/openaiCameraPlanning";

const definition = getOpenaiCameraDefinitions()[0];
const png = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]).toString("base64");

// build the bounded native-scale processor contract
const prepared = () => ({
  imageBase64: png,
  fingerprint: "a".repeat(64),
  width: 300,
  height: 90,
  sourceWidth: definition.config.frameSize.width,
  sourceHeight: definition.config.frameSize.height,
  rotationDegrees: 17,
  laneIds: definition.config.allowedAreas.map(({ id }) => id),
});

// expose canonical image and processor responses without a real camera
const setup = (processorBody: unknown = prepared()) => {
  const fetchImpl = vi
    .fn()
    .mockResolvedValueOnce(
      new Response(new Uint8Array([1, 2, 3]), {
        headers: {
          "content-type": "image/jpeg",
          "last-modified": "Fri, 23 Oct 2026 10:00:00 GMT",
          etag: "source-1",
        },
      })
    )
    .mockResolvedValueOnce(Response.json(processorBody));
  return {
    fetchImpl,
    client: new OpenaiCameraImageClient({
      endpoint: "http://processor/prepare",
      fetchImpl,
    }),
  };
};

// verify server-side image preparation remains private, bounded and identity-safe
describe("OpenAI camera image adapter", () => {
  // stale saved geometry stays rejected but identifies the safe editor recovery
  it("exposes a bounded actionable frame-size mismatch", async () => {
    const { client, fetchImpl } = setup();
    fetchImpl
      .mockReset()
      .mockResolvedValueOnce(
        new Response(new Uint8Array([1, 2, 3]), {
          headers: { "content-type": "image/jpeg" },
        })
      )
      .mockResolvedValueOnce(
        Response.json(
          {
            detail:
              "frameSize does not match decoded image dimensions (400x137 expected, 480x352 received)",
          },
          { status: 400 }
        )
      );
    await expect(
      client.prepare(definition, new AbortController().signal)
    ).rejects.toMatchObject({
      status: 422,
      message:
        "Saved camera size 400×137 does not match the current image 480×352. Refresh this camera, then Save before previewing again.",
    });
    expect(fetchImpl).toHaveBeenCalledTimes(2);
  });

  // never forward arbitrary upstream error bodies or credential-like text
  it.each([
    { detail: "secret=upstream-private-value /private/path" },
    {
      detail:
        "frameSize does not match decoded image dimensions (99999x137 expected, 480x352 received)",
    },
    {
      detail:
        "frameSize does not match decoded image dimensions (400x137 expected, 480x352 received) secret=value",
    },
  ])(
    "keeps unexpected preparation rejection details private: %j",
    async (body) => {
      const { client, fetchImpl } = setup();
      fetchImpl
        .mockReset()
        .mockResolvedValueOnce(
          new Response(new Uint8Array([1, 2, 3]), {
            headers: { "content-type": "image/jpeg" },
          })
        )
        .mockResolvedValueOnce(Response.json(body, { status: 400 }));
      await expect(
        client.prepare(definition, new AbortController().signal)
      ).rejects.toThrow(/^Camera preprocessor HTTP 400$/);
    }
  );

  // keep the configured source and every reviewed mask aligned
  it("posts masks and source geometry to the non-inference processor", async () => {
    const { client, fetchImpl } = setup();
    const frame = await client.prepare(
      definition,
      new AbortController().signal
    );
    expect(frame.image).toMatchObject({
      ...prepared(),
      cameraId: definition.cameraId,
    });
    expect(frame.frameToken).toMatch(/^[a-f0-9]{64}$/);
    expect(frame.frameUpdatedAt).toBe(Date.parse("2026-10-23T10:00:00Z"));
    expect(frame.source).toEqual({
      bytes: Buffer.from([1, 2, 3]),
      contentType: "image/jpeg",
    });
    const [url, options] = fetchImpl.mock.calls[1];
    expect(url).toBe("http://processor/prepare");
    expect(options.method).toBe("POST");
    expect(options.redirect).toBe("error");
    expect(options.headers["X-Camera-Id"]).toBe(definition.cameraId);
    expect(Buffer.from(options.body)).toEqual(frame.source?.bytes);
    expect(JSON.parse(options.headers["X-Detection-Areas"])).toEqual({
      allowedAreas: definition.config.allowedAreas,
      excludedAreas: definition.config.excludedAreas,
      frameSize: definition.config.frameSize,
    });
    expect(fetchImpl).toHaveBeenCalledTimes(2);
  });

  // reject source substitutions before performing any request
  it("rejects non-WSDOT images and credential-bearing processor URLs", async () => {
    const { client, fetchImpl } = setup();
    await expect(
      client.prepare(
        {
          ...definition,
          config: {
            ...definition.config,
            imageUrl: "http://127.0.0.1/private",
          },
        },
        new AbortController().signal
      )
    ).rejects.toThrow("WSDOT");
    expect(fetchImpl).not.toHaveBeenCalled();
    expect(
      () =>
        new OpenaiCameraImageClient({
          endpoint: "http://secret:password@processor/prepare",
        })
    ).toThrow();
  });

  // reject malformed identity, binary and geometry before paid inference
  it.each([
    { ...prepared(), laneIds: [] },
    { ...prepared(), laneIds: ["unknown-section"] },
    { ...prepared(), fingerprint: "invalid" },
    { ...prepared(), width: 0 },
    { ...prepared(), imageBase64: "bm90LWEtcG5n" },
  ])("rejects malformed prepared images %j", async (body) => {
    const { client } = setup(body);
    await expect(
      client.prepare(definition, new AbortController().signal)
    ).rejects.toThrow("Malformed");
  });

  // numeric image markers must retain the configured section order
  it("rejects a processor response that reverses lane identities", async () => {
    const firstArea = definition.config.allowedAreas[0];
    const multiLane = {
      ...definition,
      config: {
        ...definition.config,
        allowedAreas: [
          firstArea,
          { ...firstArea, id: `${firstArea.id}-second` },
        ],
      },
    };
    const { client } = setup({
      ...prepared(),
      laneIds: multiLane.config.allowedAreas.map(({ id }) => id).reverse(),
    });
    await expect(
      client.prepare(multiLane, new AbortController().signal)
    ).rejects.toThrow("Malformed");
  });

  it("accepts real nonzero half-open edges for rotated packed sections", async () => {
    const firstArea = definition.config.allowedAreas[0];
    const laneIds = [firstArea.id, `${firstArea.id}-second`];
    const multiLane = {
      ...definition,
      config: {
        ...definition.config,
        allowedAreas: [firstArea, { ...firstArea, id: laneIds[1] }],
      },
    };
    const sections = [
      {
        sourceBounds: [14, 20, 181, 113],
        packedBounds: [2, 231, 17, 412],
        rotationDegrees: 116.565051,
        laneIds: [laneIds[0]],
      },
      {
        sourceBounds: [410, 190, 579, 359],
        packedBounds: [2, 2, 15, 229],
        rotationDegrees: 45,
        laneIds: [laneIds[1]],
      },
    ];
    const { client } = setup({
      ...prepared(),
      width: 22,
      height: 446,
      sourceWidth: 600,
      sourceHeight: 400,
      rotationDegrees: 0,
      laneIds,
      sections,
    });

    const frame = await client.prepare(multiLane, new AbortController().signal);

    expect(frame.image.sections).toEqual(sections);
    expect(frame.image.rotationDegrees).toBe(0);
  });

  it("rejects a misleading global rotation for a multi-component pack", async () => {
    const firstArea = definition.config.allowedAreas[0];
    const singleLane = {
      ...definition,
      config: { ...definition.config, allowedAreas: [firstArea] },
    };
    const { client } = setup({
      ...prepared(),
      laneIds: [firstArea.id],
      rotationDegrees: 5,
      sections: [
        {
          sourceBounds: [0, 0, 2, 2],
          packedBounds: [0, 0, 2, 2],
          rotationDegrees: 5,
          laneIds: [firstArea.id],
        },
        {
          sourceBounds: [2, 2, 4, 4],
          packedBounds: [2, 0, 4, 2],
          rotationDegrees: -5,
          laneIds: [firstArea.id],
        },
      ],
    });

    await expect(
      client.prepare(singleLane, new AbortController().signal)
    ).rejects.toThrow("Malformed");
  });

  it("bounds packed component metadata at 128 sections", async () => {
    const firstArea = definition.config.allowedAreas[0];
    const singleLane = {
      ...definition,
      config: { ...definition.config, allowedAreas: [firstArea] },
    };
    const sections = Array.from({ length: 129 }, (_, index) => ({
      sourceBounds: [index, 0, index + 1, 1],
      packedBounds: [index, 0, index + 1, 1],
      rotationDegrees: 0,
      laneIds: [firstArea.id],
    }));
    const { client } = setup({
      ...prepared(),
      laneIds: [firstArea.id],
      rotationDegrees: 0,
      sections,
    });

    await expect(
      client.prepare(singleLane, new AbortController().signal)
    ).rejects.toThrow("Malformed");
  });

  it.each([
    {
      label: "empty metadata",
      sections: [],
    },
    {
      label: "source bounds outside the source",
      sections: [
        {
          sourceBounds: [
            definition.config.frameSize.width - 1,
            0,
            definition.config.frameSize.width + 1,
            1,
          ],
          packedBounds: [0, 0, 2, 2],
          rotationDegrees: 0,
          laneIds: [definition.config.allowedAreas[0].id],
        },
      ],
    },
    {
      label: "overlapping packed bounds",
      sections: [
        {
          sourceBounds: [0, 0, 2, 2],
          packedBounds: [0, 0, 2, 2],
          rotationDegrees: 0,
          laneIds: [definition.config.allowedAreas[0].id],
        },
        {
          sourceBounds: [2, 2, 4, 4],
          packedBounds: [1, 1, 3, 3],
          rotationDegrees: 0,
          laneIds: [definition.config.allowedAreas[0].id],
        },
      ],
    },
    {
      label: "out-of-range component rotation",
      sections: [
        {
          sourceBounds: [0, 0, 2, 2],
          packedBounds: [0, 0, 2, 2],
          rotationDegrees: 181,
          laneIds: [definition.config.allowedAreas[0].id],
        },
      ],
    },
    {
      label: "unknown lane membership",
      sections: [
        {
          sourceBounds: [0, 0, 2, 2],
          packedBounds: [0, 0, 2, 2],
          rotationDegrees: 0,
          laneIds: ["unknown"],
        },
      ],
    },
  ])("rejects malformed packed sections: $label", async ({ sections }) => {
    const firstArea = definition.config.allowedAreas[0];
    const singleLane = {
      ...definition,
      config: { ...definition.config, allowedAreas: [firstArea] },
    };
    const { client } = setup({
      ...prepared(),
      laneIds: [firstArea.id],
      sections,
    });
    await expect(
      client.prepare(singleLane, new AbortController().signal)
    ).rejects.toThrow("Malformed");
  });

  // cap raw image bytes even when the trusted upstream advertises a bad payload
  it("rejects oversized source bodies before contacting the processor", async () => {
    const fetchImpl = vi.fn().mockResolvedValue(
      new Response("large", {
        headers: { "content-length": String(9 * 1024 * 1024) },
      })
    );
    const client = new OpenaiCameraImageClient({
      endpoint: "http://processor/prepare",
      fetchImpl,
    });
    await expect(
      client.prepare(definition, new AbortController().signal)
    ).rejects.toThrow("size limit");
    expect(fetchImpl).toHaveBeenCalledTimes(1);
  });
});
