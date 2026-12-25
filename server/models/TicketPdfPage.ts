import { DataTypes, Model } from "sequelize";

import { db } from "~/lib/db";

// map ordered private png blobs without defining a public reader
export class TicketPdfPage extends Model {
  declare documentId: string;
  declare ordinal: number;
  declare width: number;
  declare height: number;
  declare mimeType: "image/png";
  declare png: Buffer;
}

TicketPdfPage.init(
  {
    documentId: {
      field: "document_id",
      primaryKey: true,
      type: DataTypes.UUID,
    },
    height: { allowNull: false, type: DataTypes.INTEGER },
    mimeType: { allowNull: false, field: "mime_type", type: DataTypes.TEXT },
    ordinal: { primaryKey: true, type: DataTypes.INTEGER },
    png: { allowNull: false, type: DataTypes.BLOB },
    width: { allowNull: false, type: DataTypes.INTEGER },
  },
  { sequelize: db, tableName: "ticket_pdf_pages", timestamps: false }
);
